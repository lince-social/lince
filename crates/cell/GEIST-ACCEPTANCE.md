# Geist verification record

All sixteen [Geist specifications](#verified-specifications) have passed the agreed verification cycle in Niri. See the [overview](../../institute/trails/geist/Geist.lingua) for how they fit together and the [operator guide](GEIST.md) for using a behavior. The results below distinguish integration tests from candidate performance and physical measurements.

## Integrated verification on `ff833aa55`

[Integration](https://github.com/lince-social/lince/actions/runs/49873097778), [focused checks](https://github.com/lince-social/lince/actions/runs/49873097817), [display rehearsals](https://github.com/lince-social/lince/actions/runs/49873098096) and the [Linux build](https://github.com/lince-social/lince/actions/runs/49873092299) used `ff833aa550cf7a799defac04fd8a15cf218f1b39`. This is the code revision behind the Niri results. The archive preserves the executable examples under their original stage numbers. [Physical Park measurements](#deferred-park-measurements) remain deferred.

### Product and models

- All 55 suite entries, 274 named case results and 27 executable specification examples passed. Rechecking 24 logs found one successful observation per named case, including recovery of a private event after interrupted writes. The source audit had no working patch and no missing owner pair. The 11 combined journeys covered A–E and F1–F6.
- The audit spans 78 packages, 163 families and 2,280 versioned operations. Cell contributed 1,288 allowed and refused pairs. The desktop contributed 992. Comparing their IDs against an independent local repeat found no omissions, additions or overlap. In this deployment 1,183 requests exercised their owner directly, 656 reached the owner's outbox and 441 received review and were declined. Queuing and review do not establish a physical effect. The inventory reports fixture coverage. It leaves general target-scene coverage unknown.
- Both restart suites passed 46 of 46 checks. Scripted Fiote, direct and expert routes on the hillside used three synthetic users and produced the same task, permissions, quality and four products. They chose option 7 of 7, with nine hours of sun at a cost of 20,042 minor units. This comparison tests separate histories. It does not establish ease of use for human participants. The earlier live language trial used an isolated, offline model on `2ae329ec0`.
- The six trained controllers passed all 1,152 starts across four cohorts. ONNX replay matched 1,152,000 decisions. Stress trials passed 1,131 of 1,152. Supervised seed 7 lost 15 gust cases. PPO seeds 7 and 27 lost two and four. No failures occurred in the delay, heavy bob or damping trials.
- The 64 trials consist of 32 pairs, including deliberately weak candidates. Each matrix records 1,194 passing criteria, 26 misses and four unavailable peak measurements. The controller taught with a short hand demonstration failed both unassisted trials. Two policies stayed at rest, missing eight swing criteria and leaving four peaks undefined. A linear forecast beat the latent predictor at each of eight horizons on both runs.

The regular, desktop and optimized Actions runs matched all 64 trials. Two laptop runs with separate profiles also matched. An independent calculation from the recorded observations reproduced all 1,224 verdicts in each of the five matrices. The direct comparison across machines reports one difference on each trial. The runner in Actions could not enforce the process limit and recorded trusted execution. The laptop enforced confinement. All other compared fields agreed.

### Isolated laptop measurements

The laptop ran Niri on an i7-1165G7 with Iris Xe, 16 GiB and a Btrfs SSD. Each run used a verified Actions build with the loader and library paths relocated for this host. The fixture directories and application profiles were private. Each selected measurement ran alone.

| Workload | Observations | Scope |
| --- | --- | --- |
| Adoption on 1 / 10 / 100 pages | Warm acknowledgement p95 was 3.652 / 4.253 / 4.067 ms. Peak durability was 5.035 / 4.993 / 4.498 ms. | 100 warm submissions and one cold submission per size. All 303 reopened and retried with the original receipt. The 5 ms target starts at validated submission. Including preparation, warm total p95 was 16.55 / 18.71 / 19.16 ms. |
| Idle roles | 1,000 greetings stayed idle for a real minute with zero extra kernel wakes or policy evaluations. All 1,000 ran on the trigger. Cancellation left no active role or timer. | Headless kernel and policy. Desktop wake counts remain deferred. |
| Local context | Warm first-page p95 was 0.097 / 0.095 / 0.093 ms at 10,000 / 100,000 / 1,000,000 placements. First requests used 10,517 / 10,522 / 10,515 bytes and the same number of fixture tokens. A changed field required 386 bytes. | No omissions. Initial indexing took 16 / 145 / 1,701 ms, charged separately. |
| Controller allocation | Zero hot allocations in all 30 baseline groups and the 15 Prepared groups, including interruption and release on the prepared path. The checked path allocated 43,290,000 times during decisions. | Each active route in the allocation test made 1,665,000 owner calls. All 15 lifecycle checks returned to four descriptors, zero live bytes, zero deadlines and zero held outputs at retirement. |
| Private placement | Cold 69.01 ms. At 100 warm presses, p95 was 20.63 ms and the maximum was 24.37 ms. A separate press reached a clickable proxy, refined geometry, a verified trial and adoption at 13.81 / 81.80 / 108.92 / 151.27 ms. | The 100 ms p95 goal applies to the initial proxy in the mounted panel. Presentation on the physical display is deferred. |
| Recorded media | Ten opens and releases of a GIF, a photo and stereo audio. Peak growth reached 75,624,448 bytes against 149,794,816 allowed. The plateau check passed. | Counts private input and preview storage. The test uses a virtual sample clock with no GPU or separate worker. |
| Scheduled controller | Across 1 / 10 / 100 roles, the worst Prepared decision p99 was 0.043 / 0.128 / 0.874 ms. The checked path reached 0.046 / 0.174 / 1.253 ms. All 90 groups met every 20 ms boundary. | Each group used 500 warm-ups and 3,000 measured batches at 50 Hz. Prepared recorded a minimum slack of 17.83 ms, with no hot loads, refusals, skips or duplicates. The 1 ms limit covers the entire prepared decision batch. |
| Search and training | The bell planner found 9 feasible candidates out of 19. For 100 comparisons, exhaustive p99 was 1.314 ms. Ranking plus verification took 0.381 ms p99 after a 31.89 ms fit. The winner never changed and no feasible result was missed. | The reference swing passed 101 of 101 trials. Slowest simulation exceeded 13,300 simulated seconds per second. Worst cooperative return was 1.18 ms. Acknowledgement, worker exit and lease release each took under 1 ms. |

The timing fixture uses a frozen, untrained network with seed 27 to make workload comparisons repeatable. Its 288 swing trials ran at 466.8 trials/s and produced zero feasible solutions. The bell experiment achieved 4,436.3 trials/s and 236.84 feasible results per million steps. The trained policies and the reference swing above have separate effectiveness results.

### Choosing a model call path

For continuous 50 Hz control, prepare the controller before starting the simulation. For an occasional calculation that needs a saved decision history, a Command, provider or model graph can use the same registered operation. The ordinary cached Cell artifact also met the timing limit on this tiny example. New workloads need their own measurements.

Both echo and `y = 0.75x + 0.125` produced equivalent, bounded owner actions on all six paths. All released correctly. Each workload used five rotations of the route order. Each repetition measured one initial call, 100 individual calls and 3,000 scheduled calls after 500 warm-ups. The figures below are **echo / affine** in milliseconds. Initial is the median first invocation after activation. Each p99 is the highest of the five measured p99s. The final column counts missed 20 ms deadlines out of 15,000 for each workload.

| Path | Initial | Individual p99 | Scheduled p99 | Misses |
| --- | ---: | ---: | ---: | ---: |
| Command launching the calculation | 118.23 / 121.13 | 174.62 / 709.89 | 186.39 / 228.19 | 15,000 / 15,000 |
| Command launching a client | 120.09 / 136.52 | 738.87 / 1,131.37 | 257.20 / 243.97 | 15,000 / 15,000 |
| Persistent service through the binding | 58.52 / 58.14 | 94.00 / 520.66 | 126.74 / 178.46 | 15,000 / 15,000 |
| Model through the binding graph | 71.50 / 55.91 | 97.17 / 71.80 | 125.36 / 108.92 | 15,000 / 15,000 |
| Ordinary Cell artifact | 14.39 / 21.25 | 0.267 / 0.200 | 0.644 / 0.599 | 0 / 0 |
| Prepared controller | 0.0042 / 0.0042 | 0.0011 / 0.0008 | 0.0271 / 0.0273 | 0 / 0 |

The Command client and direct service shared a warm server. It loaded the affine model once. The first two paths launched a process per call and recorded ten durable archive writes per scheduled call. The service and graph each recorded eight. The two direct numerical paths recorded none. The graph and ordinary Cell calls both hit the model cache on all 15,000 sustained calls per workload. The results include transport, persistence and the test worker's own accounting. These figures cannot isolate shell overhead. Only the Prepared route has the 1 ms p99 and zero missed deadline acceptance requirement.

### Intel and software rendering

All 64 offscreen Intel cases passed together in `intel-full`. The ten software lanes also passed the same 64 checks. Both used the same verified application and driver. The five UI cases checked the Protein Area filter, both edit panel sizes and the binding inspector, including selections and glyph pixels.

On the first Intel run, 63 of 64 cases passed. In the stalled preview, pulse four arrived after 5.80 ms but expired during 1.011 s of handling. It produced no action. The first pass has no individual sync times. A separate full attempt ended on a termination signal during case 33, so it contributes no verdict.

The new private event route persists one intent before the final freshness, source and endpoint checks. Sequence, receipt and head follow the action. In three separate traced stalled previews the 15 intent syncs took 3.30–6.58 ms each. All 15 committed. The 50 ms Intel lifetime still applies when authorizing the effect. Saving the final receipt can finish later. The traces establish the order on those runs. They cannot explain the earlier delay or guarantee a bound under all storage conditions.

The complete pass and two separate untraced media runs each processed 2,400 generated 1080p frames with matching stereo blocks in four modes. All 60 pulse edges committed in order with one effect per edge. Each stalled preview skipped 590 replaceable pictures and preserved the five edges. Each additional synchronous consumer shared all 600 leases and an additional asynchronous queue was refused. Stage still copies uploaded images to staging memory. Physical cadence, press-to-presentation latency and compositor costs remain deferred.

### Evidence and exclusions

The software job records `software_complete=true` and leaves hardware unmeasured. The local reconciliation matched the revision, executables, suite manifests, reports and raw measurements. All six selected samples ran without suspension or overlap. The selected timing and dispatch runs recorded no concurrent build activity.

The first scheduled run, `control-wGSJrweV`, failed. A lid closure suspended the laptop for 2,205.83 s during the second disabled ten-instance baseline. That group missed 77 deadlines. Its worst scheduled duration reached 1.542 s while its slowest decision took 0.066 ms. The 15 Prepared groups had zero misses. The interrupted run is excluded in full. An additional controller run ended on a termination signal after 85 minutes. The first model dispatch run overlapped an independent local compilation and was stopped. Neither supplied a score. A complete controller repeat met its budget at 0.858 ms p99 for 100 roles. A documentation commit landed during that repeat, so the table uses a fresh, quiet measurement.

The local evidence file `target/geist-audit/49873097778/geist-ff833aa55-niri.zip` includes 73 files and a SHA-256 list. The `excluded/` directory preserves the missed Intel pulse, the interrupted baseline and the earlier complete controller repeat. The results cover the tested fixtures on Niri. Physical Park measurements have no verdict.

| File | SHA-256 |
| --- | --- |
| Local evidence ZIP | `a3358b6960dca31a20df1a57e8cc5d18720ea80a07af34675df9ca212ddbda5e` |
| `niri-reconciliation.json` | `18ca96a0ef8935dcbcb2d1fc64d4758de7c959c67e904aa89b361a7ad5a2a991` |
| Actions `acceptance.json` | `26ffb43f17ba0bf481d732f5bc44b3980c02319b3a7c94e1852dddccc0f68b8a` |
| Regular `matrix.json` | `7dcdb5d46e9487f9a60a919ae235d2969649228dafaa38baf97f769bf5d02e56` |
| Optimized archive | `adf32153bb24950240936c5b309228223e6135cc3da907a59c35e339df3ae312` |
| Placement archive | `35af3b803a525660cbbec8d5c5d06b90e3652a3daffeb3aa8a1134634895bb16` |
| Display archive | `fd3a03e00dc014cb401fb064a43c92c384e1f055b2a80328e2dec6df94c8630b` |

## Verified specifications

The reference files keep the original acceptance conditions and executable examples. The integrated suite compiles each example once. Each row links the original evidence for that part of the system. The integrated revision above repeats the named cases together.

| Specification | Verification | Observations |
| --- | --- | --- |
| [01 · Existing controls and delegated decisions](../../institute/trails/geist-reference/01-controls.lingua) | [Integrated cases](https://github.com/lince-social/lince/actions/runs/49749138843) and [Intel bundle](https://github.com/lince-social/lince/actions/runs/49749138949) · `bab7ad678` | All 43 named cases passed. Native and delegated edits matched, preserved distinct actors and reversed exactly after reopening. Revocation, deletion, stale or duplicate replies and unrelated edits obeyed field-level checks. The same joint switched between manual and Welcome control. Private event recovery preserved a single effect across duplicate delivery and consecutive interruptions. |
| [02 · Time and motion](../../institute/trails/geist-reference/02-time.lingua) | [Motion and scheduling suite](https://github.com/lince-social/lince/actions/runs/49700056706/job/153094900094), [mounted controls](https://github.com/lince-social/lince/actions/runs/49672974695) and local tests of the finite pendulum and visit added in `ad1e08d68` | At 1 and 0.5 ms steps, the ideal bob accepted −0.20, 0 and +0.20 rad/s within 10⁻¹². Turning error stayed within 0.01°. The finite bob separately bounded joint closure below 0.1 mm and energy drift below 0.5 mJ. The visit preserved eight overrides across refresh, pause and restore at 3.15 s. Power loss and cancellation exposed the correct firmware state. Cancelling weight at 0.3 m/s still gave 0.3 m rise in one second. Position feedback settled within 1 mm. |
| [03 · Group behavior and spatial fields](../../institute/trails/geist-reference/03-areas.lingua) | [Private and nested fields](https://github.com/lince-social/lince/actions/runs/49679581198) at `aa4817dd2`, [Cell subscription](https://github.com/lince-social/lince/actions/runs/49671519423) at `9ac54923c` and [integrated cases](https://github.com/lince-social/lince/actions/runs/49672974695) at `9c81e41f2` | The ten group and field cases passed across these runs, including deduplication, grant loss and late replies after exit. Both Area trials passed all 14 measurements each. Reversing storage order preserved the forces, transferred mass balanced, opposing fields cancelled, and the three room visits shared a count while retaining separate board memories. |
| [04 · Design changes during a simulation](../../institute/trails/geist-reference/04-redesign.lingua) | [Laboratory and optimized studies](https://github.com/lince-social/lince/actions/runs/49679581198) at `aa4817dd2`, with [integrated checks](https://github.com/lince-social/lince/actions/runs/49672974695) at `9c81e41f2` | The five required cases passed. Six pairs of trials replayed with 56 of 56 checks. The moving link retained its position and speed. The qualifying design reached 0.02016 rad and 0.03702 rad/s including uncertainty, then swung freely in all three tests. Rejected contact growth, stale dependencies, competing reservations, cancellation and recovery on both sides of the journal decision kept one authoritative result. See 16 for the storage measurements. |
| [05 · Engineering](../../institute/trails/geist/05-engineering.lingua) | [Laboratory owner checks](https://github.com/lince-social/lince/actions/runs/49700056706/job/153094900094) and local mounted editor and scene tests at `4c2bf041e` | All 19 engineering tests passed. The editor replayed the board route, extracted die layout and one changed fastener. A shared bolt or grain change refreshed its dependants and matched a clean rebuild after reopen. The sibling stayed unchanged. Signed motion covered all six axes. Independent jaw motion, the load limit on a reachable pose, a refused sibling loop and recolouring without physical changes also passed. The die comparison uses the declared extraction model. |
| [06 · Goals and experiments](../../institute/trails/geist-reference/06-goals.lingua) | [Independent goal and cancellation cases](https://github.com/lince-social/lince/actions/runs/49700056706/job/153094900094) and seven private mounted journeys at `4c2bf041e` | Fiote, direct and expert controls kept identical hillside products and reopened them. The Welcome task reproduced the same hinge trajectory. Without a provider the local experiment ran. Restricting a running redesign to torque invalidated its old answer, cancellation stopped the replacement and a locked clock failed the physical goal. |
| [07 · Training](../../institute/trails/geist-reference/07-training.lingua) | [Frozen policies and independent baselines](https://github.com/lince-social/lince/actions/runs/49688146079) at `c5395e888`, [training and settling](https://github.com/lince-social/lince/actions/runs/49683004198), [checkpoint recovery](https://github.com/lince-social/lince/actions/runs/49678439280) and [corrections and deployment](https://github.com/lince-social/lince/actions/runs/49674783722). | Supervised and PPO seeds 7, 17 and 27 passed 1,152 of 1,152 nominal episodes across four cohorts. Native and ONNX agreed on all 1,152,000 decisions. Delay, heavier load and damping each passed 288 of 288. Gusts passed 267 of 288, with 33, 48, 48 for supervised and 46, 48, 44 for PPO. The energy reference passed 46 of 48 gust trials and the passive baseline passed none. Keep the gust limitation visible when choosing a policy. |
| [08 · Karma and activation](../../institute/trails/geist-reference/08-karma.lingua) | [Offline search and refusal cases](https://github.com/lince-social/lince/actions/runs/49683004198), [frozen study](https://github.com/lince-social/lince/actions/runs/49688146079) and [event and restart tests](https://github.com/lince-social/lince/actions/runs/49672974695). Private mounted run at `d76a270ce` with the carriage and audio checks from `8ac1ba4fe`. | Search evaluated 24 formulas. The compact rule learned from 500 examples stayed within 0.000108 N·m of its teacher against a 0.005 N·m limit. All 1,500 gust decisions matched after reopening. Saturation, stale or missing wind, deadband and the conflicting teacher case passed. Direct control, a Rule and a structured provider drove one carriage. Blocked or replaced rails did not move. All 11 Cell Karma cases passed, including cancellation and offline execution. |
| [09 · Using existing models and skills](../../institute/trails/geist-reference/09-deployment.lingua) | [Integration](https://github.com/lince-social/lince/actions/runs/49873097778) · `ff833aa55` and [isolated model selection](https://github.com/lince-social/lince/actions/runs/49681031184) · `2ae329ec0` | All 29 named checks passed, including independent ONNX import, policy round trips, angle and tensor conversions, separate instance state, missing samples, unsupported operators and late replies. Both trained policies produced eight late reversals. Supervised and PPO peak errors were 1.238° and 0.660°. Two stationary baselines failed to swing. A scripted provider tested the ordinary Rule path. The separate offline Qwen trial selected the right saved Rule in three synthetic examples with host-built arguments. |
| [10 · Predicting and choosing futures](../../institute/trails/geist-reference/10-prediction.lingua) | [Worker trials](https://github.com/lince-social/lince/actions/runs/49749138843) and [mounted placement](https://github.com/lince-social/lince/actions/runs/49749138858) · `bab7ad678` | All 25 named cases passed. The particle study retained rejected and saturated actions, separate validation and held-out trajectories and all eight forecast horizons. The bell rang once at 291 ms with no contact. A wrong contact prediction despite zero latent error and a 20 ms horizon without a feasible impulse both kept the model from acting. |
| [11 · World context](../../institute/trails/geist-reference/11-context.lingua) | [Isolated optimized reads](https://github.com/lince-social/lince/actions/runs/49688146079) at `c5395e888`, [site checks](https://github.com/lince-social/lince/actions/runs/49683004198) and local grant tests at `896d66185` | At 10,000 / 100,000 / 1,000,000 placements, warm p95 was 90.385 / 86.310 / 89.089 µs and 86.479 / 92.950 / 92.675 µs. Each query visited 16 cells and 64 candidates. All 100 cache hits retained 0.5 m separation with zero omissions. The 10,517 / 10,522 / 10,515 byte first pages shrank to 386 byte deltas under a conservative one-token-per-byte bound. Tests traced the upstream fill, restarted Fiote and rejected a changed owner, stale member and revoked then restored grant between pages. |
| [12 · Reconstruction](../../institute/trails/geist-reference/12-reconstruction.lingua) | [Registration and recapture](https://github.com/lince-social/lince/actions/runs/49683004198) at `216fecb38` and the local placement and site suites with `edbf2eb99` Laboratory changes | Held-out controls stayed separate from fitting. Duplicated or ambiguous observations could not create stock. Two cameras followed one promoted occurrence through movement, zoom, picking, contact, reopening and undo. A hidden mechanism remained unknown. Independent overrides survived an updated frame and invalid calibration blocked reuse. These cases use fixtures and recorded observations. |
| [13 · Material accounting](../../institute/trails/geist/13-materials.lingua) | [Lot and earthwork checks](https://github.com/lince-social/lince/actions/runs/49683004198) at `216fecb38` and the isolated recovery suite with `e1e8224e1` | The 19,200 kg cut closed with 14,400 kg of fill and 4,800 kg in stock. Beam and soil traces survived recovery. Missing mass, double use, an unlocated output, stockpile overflow and changing the dry timber balance during drying all failed as intended. Reopening an interrupted publication kept geometry and inventory together. |
| [14 · Homestead planning](../../institute/trails/geist-reference/14-homestead.lingua) | [Independent plans and constraints](https://github.com/lince-social/lince/actions/runs/49683004198) and [repeated hillside trials](https://github.com/lince-social/lince/actions/runs/49688146079) at `c5395e888` | The site cases identified protected trees, short timber, inadequate stock space, stale observations and blocked drainage. Revised plans matched full recalculation. Repeated trials agreed for Direct (76), Sequential (36), Supernatural (36) and Occupied (128). The captured-site worker exercise repeated with the new publication path, including a fresh process, retained material destinations and authorized undo. |
| [15 · Bridge, chair and waiting policies](../../institute/trails/geist-reference/15-scenarios.lingua) | [Focused verification](https://github.com/lince-social/lince/actions/runs/49712775028) · `61c531870` | All 29 named cases and 82 scenario measurements passed. The bridge planners handled weak stone, four removals and delayed radio contact. The earlier 46,250-byte bridge evidence payload replayed exactly. The same chair accepted a button, a Frequency and authorized synthetic audio. The saved passive design repeated the floor test after its controller was removed. |
| [16 · Integration and evidence](../../institute/trails/geist-reference/16-verification.lingua) | [Combined run](https://github.com/lince-social/lince/actions/runs/49873097778) · `ff833aa55` and [display build and software rehearsals](https://github.com/lince-social/lince/actions/runs/49873098096) | All 274 named results, 27 executable examples, 11 journeys and 2,280 owner pairs verified. The two renderers each passed 64 offscreen cases. All six isolated laptop measurements met their required targets. [Park output measurements](#deferred-park-measurements) remain deferred. |

## Earlier software checks on `bab7ad678`

The [integration run](https://github.com/lince-social/lince/actions/runs/49749138843), [focused checks](https://github.com/lince-social/lince/actions/runs/49749138858), [display rehearsals](https://github.com/lince-social/lince/actions/runs/49749138949) and [Linux build](https://github.com/lince-social/lince/actions/runs/49749134036) used `bab7ad678c92f18d72edc8c531c96db6baa6f022`. The implementation report records an empty working patch. The integrated suite passed 55 checks and linked 269 named case results across all 16 specifications. The 27 executable plan examples passed.

| What to inspect in the integration artifacts | Result |
| --- | --- |
| `implementation.json`, `case-evidence.jsonl` and `operation-evidence.jsonl` | 78 packages, 163 families, 2,280 versioned operations. Cell and the mounted desktop contributed 1,288 and 992 disjoint success and refusal pairs. The independent local repeat found the same union and no gaps. |
| Authority recorded at the owner | 1,183 operations exercised their owner, 656 stopped at the outbox, and 441 reached review and were declined. No device or remote effect is inferred from an outbox entry. Target-scene coverage remains specific to the selected deployment. |
| `acceptance.json` and `matrix.json` | Desktop and optimized workers each matched the regular worker on all 64 trials, including identity, inputs, steps, trace digests, feasibility and measurements. The regular matrix has SHA-256 `286a01d7451a996daf5392823e8326b3dfd20c8bafc76b483a2c31a9c28b4fde`. |
| `study-restarts.json`, `rendered-studies.json` and `hillside-users.json` | Both modes passed 46/46 restart checks. Clock, bridge and hillside ran again from saved data. Scripted Fiote, direct and expert users had separate histories, the same local authority and identical tasks, grants, quality and four product digests. All selected layout index 6 of seven, with 9 hours of sunlight and a cost of 20,042 minor units. This tests workflow agreement. Human usability and a live provider need separate evidence. |

Each matrix preserves **1,194 passes, 26 misses and four unavailable measurements** out of 1,224. The hand demonstration missed two targets. The imitation and imported baseline policies settled at rest, missing eight swing targets and leaving four swing peaks unavailable. At all eight horizons the decoded latent forecast lost to the linear predictor in both runs. These model outcomes remain visible even though replay reproduced them.

The separate [particle example](../geist/examples/particle.rs) and the Laboratory worker both trained for 2,000 updates on trajectories 0–15. All eight final float32 values of the fixed eight-action probe agreed bit for bit on the laptop. The printed example differed from CI by at most 0.00000005 per coordinate. The scored split kept trajectories 16–23 for testing and 24–31 for validation, with 72 windows in each. At step eight the latent predictor beat persistence by 0.03184829 in latent mean squared error. Its decoded state error exceeded the validation-selected linear model by 0.02154698. The simulator kept control.

For the swing study, supervised and PPO policies trained from seeds 7, 17 and 27. The fresh cohort and three older cohorts passed all 1,152 starts. The exported ONNX policies matched all 1,152,000 decisions. The stress suite passed 1,131 of 1,152 starts. All 21 losses were in gusts. The supervised policies scored 33, 48 and 48 out of 48 in seed order. PPO scored 46, 48 and 44. The comparison selected the learned controller for all three supervised runs and kept the existing energy controller for all three PPO runs.

Two independent local runs of the downloaded release matched exactly across 64 trials. The original comparison against CI reported a difference in process enforcement on every row. CI reported `trusted (not held: processes)` and the laptop reported `confined`. All other compared fields matched. The stricter cross-host check remains recorded as a mismatch.

The private Intel rehearsal passed 64/64 workloads on Niri. It included 28 motion cases, 12 live control cases, 11 workflows, five interface requirements, four generated media paths and four checks for memory, idle, preview and adoption. Each of the four media paths ran twice more in isolation. All 60 pulses produced ordered receipts and both expected counter changes. The maximum capture-to-handler delay was 7.26 ms. The 50 ms capture limit was unchanged. This rehearsal checks correctness on the GPU. It cannot measure physical presentation in Park.

## Earlier local measurements on `bab7ad678`

The laptop ran Niri on an Intel i7-1165G7 with Iris Xe, 16 GiB of memory and a Btrfs SSD. Each profile used a private directory and the corresponding verified Actions executable. No other test or build ran locally at the same time. The driver kept the machine awake only during the timed process. The public run numbers identify the builds. The observations below were made on this laptop.

| Workload | Measurements | Interpretation |
| --- | --- | --- |
| Mounted placement | One cold request took 24.765 ms. The 100 warm presses had p95 18.227 ms and a maximum of 27.230 ms. | Passed the 100 ms p95 goal. Every press submitted work to the worker. This measures the mounted panel in a private session. |
| Recorded media | Ten open and release cycles. Decoded source 37,448,704 bytes, peak growth 75,583,488 bytes, allowance 149,794,816 bytes. | Passed the peak and plateau limits for the generated GIF, photo and stereo PCM. No camera or microphone was used. |
| Placement workflow | From a separate preview press the proxy became clickable at 18.617 ms, editable geometry arrived at 85.426 ms, the verified position trial ended at 109.498 ms and adoption ended at 149.597 ms. | These are cumulative workflow times on the mounted panel. The separate storage profile starts its acknowledgement timer after validation. |
| Scheduled controller | Five runs of 3,000 measured batches after 500 warm-ups at each scale. Worst Prepared p99 was 0.046 / 0.125 / 0.882 ms for 1 / 10 / 100 roles. | All 90 scheduled groups passed the deadline checks. Minimum Prepared slack was 18.06 ms. The diagnostic Checked route reached 1.227 ms p99. The reference swing ran faster than real time. Stop acknowledgement peaked at 0.160 ms. |
| Bell planning | 100 snapshots. Exhaustive p99 was 1.301 ms. Ranking plus verification took 0.432 ms p99. The one-time fit took 31.127 ms. No change of winner, no missed feasible plan, no delay or 20 ms deadline miss. | The ranking shortcut qualified on this fixture. The simulator still verifies every action. The test used 305,000 verification steps against 1,676,400 exhaustive steps. |
| Controller allocation | Thirty baseline and sixty owner runs. All fifteen Prepared runs recorded zero decision, interruption and release allocations. All lifecycle checks released resources. | The synchronous fast path passed. The separate Checked path allocated 43,290,000 times during its measured decisions. Lifecycle setup and cross-process memory have separate accounting. |

## Earlier verification runs

Each row records the revision and scope of one run. Local correctness checks use private profiles. Hardware results use verified Actions binaries. The integrated revision above supersedes these measurements for the current pass.

| Run | What ran | What it established |
| --- | --- | --- |
| [49843399329](https://github.com/lince-social/lince/actions/runs/49843399329) · `f0f28d765` | First grouped staging run, optimized host only | Acknowledgement p95 of 3.787 / 4.159 / 4.610 ms. Slowest durable write took 5.133 ms. A later change fenced interrupted directory creation before taking the first lease. |
| [49845872638](https://github.com/lince-social/lince/actions/runs/49845872638) · `242d02f4e` | First and second runs of the focused host executable | **First missed, second passed.** Acknowledgement p95 was 5.600 / 6.096 / 6.068 ms, then 4.445 / 4.572 / 4.002 ms. Peak durability was 8.022 and 5.026 ms. The device reported 16,427 and 12,028 discard requests across the respective checks. These counters include unrelated activity and do not establish the cause. Every write survived reopening and retry. |
| [49845872721](https://github.com/lince-social/lince/actions/runs/49845872721) · `242d02f4e` | [Focused](https://github.com/lince-social/lince/actions/runs/49845872638) and integrated checks after fencing branch creation | All 55 suites, 273 named cases and 27 examples passed. The two CI workers matched all 64 trials. Two local optimized passes agreed with each other. Only the confinement field differed across hosts. Independent Cell and desktop checks covered the same 2,280 operations. The integrated and focused host executables shared SHA-256 `2c040e26d739130557640bf67d249db5ae14bc2f29d44935550498060198aa7d`. |
| [49845872820](https://github.com/lince-social/lince/actions/runs/49845872820) · `242d02f4e` | 64 software rehearsals, then 64 offscreen Intel cases in Niri | **Intel failed one case.** All software cases passed. With a deliberately stalled preview on Intel the five pulses reached the handler in at most 3.37 ms. Three expired before the owner effect. A separate traced repeat passed, spending 18.66–21.59 ms in four pre-dispatch file and directory syncs per pulse. That diagnostic cannot attribute the earlier expiry to any one cause. |
| [49749138843](https://github.com/lince-social/lince/actions/runs/49749138843) · `bab7ad678` | First isolated host run on Niri, 100 warm writes at each size | **Failed** 5 ms acknowledgement p95 at 29.310 / 71.001 / 5.246 ms for 1 / 10 / 100 pages. Worst durability was 95.319 ms at 10 pages. Publication p95 stayed below 0.09 ms. System-wide counters included 862 discard requests. This association alone does not establish the cause. All 303 receipts reopened and duplicate retries succeeded. |
| [49749138843](https://github.com/lince-social/lince/actions/runs/49749138843) · `bab7ad678` | Same host profile after the scheduled controller check | **Failed** 10-page acknowledgement at 5.903 ms p95. The 1- and 100-page results passed at 4.913 and 4.134 ms. Maximum durability was 12.053 ms. All three sizes reopened and deduplicated every receipt. |
| [49749138843](https://github.com/lince-social/lince/actions/runs/49749138843) · `bab7ad678` | Three further consecutive host profiles before grouped preparation | **Failed** at least one limit in each trial. Acknowledgement p95 in ms for 1 / 10 / 100 pages was 3.777 / 5.045 / 3.898, then 30.609 / 3.508 / 3.913, then 5.001 / 59.502 / 5.203. Maximum durability was 5.365, 42.416 and 75.952 ms respectively. No acceptance limit changed. |
| [49749138843](https://github.com/lince-social/lince/actions/runs/49749138843) · `bab7ad678` | Same host executable with the runner relocating only the program under test | **Passed** this sample. Acknowledgement p95 was 3.935 / 3.779 / 4.637 ms. Maximum durability was 10.996 ms. The setup avoided modifying unrelated executables before measurement. Variability across the earlier samples prevents crediting this improvement to a code change. |
| [49722851955](https://github.com/lince-social/lince/actions/runs/49722851955) · `70c1d33a0` | Isolated dispatch comparison on Niri | **Interrupted** after 47 of 60 blocks. The system suspended for 7,128 s during the third affine client series. The in-flight decision expired on resume. No timing result was accepted. The replacement run uses a sleep inhibitor scoped to the measurement and keeps the decision deadline. |
| [49722851886](https://github.com/lince-social/lince/actions/runs/49722851886) · `70c1d33a0` | Private Intel short suite on Niri, including four generated 1080p streams | **Failed** one of 64 checks. The single-consumer stream delivered all five pulses to Cell within 6.5 ms of capture. Three expired before dispatch. Both counters stopped at two. The other three streams each committed all five in order. The repeat keeps the 50 ms capture deadline and requires both effects for every pulse. |
| [49696024157](https://github.com/lince-social/lince/actions/runs/49696024157) · `edbf2eb99` | Two isolated reference SSD trials after introducing the checksummed private decision slot. Archive SHA-256 `f2dc2bff0051c36c55b96c60066da7ff9f7ab1d86be464fd357476b0e753136b`. | At 1 / 10 / 100 pages, p95 acknowledgement was 5.551 / 4.573 / 4.001 ms on the first run and 3.810 / 4.535 / 4.302 ms on repeat. The first single-page sample set missed the 5 ms target. The repeat met all three. The worst warm sync took 7.352 ms against 50 ms. All 606 decisions reopened and deduplicated on retry. Both one-minute idle checks passed. |
| [49688146079](https://github.com/lince-social/lince/actions/runs/49688146079) · `c5395e888` | Two isolated runs on the reference SSD. Verified archive SHA-256 `bf9fdd58c982fe38616d25ee878e4890c4ba45bac34f25172c4572004383193b` | For 1 / 10 / 100 pages, p95 acknowledgement was 4.772 / 5.673 / 4.637 ms and 5.228 / 4.936 / 5.068 ms. Durability stayed within 6.206 ms. Both one-minute idle checks with 1,000 roles passed. The 5 ms acknowledgement goal remains open. |
| [49712775028](https://github.com/lince-social/lince/actions/runs/49712775028) · `61c531870` | Private placement and recorded playback on Niri, in separate processes | **Failed** the 100 ms placement target at 103.829 ms p95. Delays clustered in the middle of the sequence. **Invalid** first memory cycle. The closing high-water reading of 70,296 KiB was below an observed 70,348 KiB. The verifier rejected the report. |
| [49681031184](https://github.com/lince-social/lince/actions/runs/49681031184) · `2ae329ec0` | Synthetic Welcome and Hillside tasks in an isolated offline session with Qwen3-0.6B. The evidence ZIP has SHA-256 `8fb8189326b4221d0cccda5eb5c23eb293851534b4bcba950ec5fbde36033759`. | Two direct tasks and three Fiote trials admitted five worker requests and released all five. The owner refused a different conversation, a stale revision and a disabled binding. External provider cost was $0. This covers the sampled local model and tasks only. |
| [49669362131](https://github.com/lince-social/lince/actions/runs/49669362131) · `98c009a1f` | Release host profiles on the i7-1165G7, Iris Xe, 16 GiB, btrfs SSD. Private directories, isolated headless processes. | 1,000 sleeping roles had zero evaluations or kernel wakes in 60.00022 s. The 100 warm first-page requests at each of 10,000 / 100,000 / 1,000,000 placements took 0.091071 / 0.092066 / 0.094201 ms p95 against 50 ms. Each inspected 64 candidates with 100 cache hits and no omissions. The request including its envelope used 10,517 / 10,522 / 10,515 bytes and the same count of fixture byte tokens. One visible edit required 386 bytes. The smallest axis gap was 0.5 m. Visible proxy timing remains separate. |
| [49669362131](https://github.com/lince-social/lince/actions/runs/49669362131) · `98c009a1f` | Same release and isolation, 100 warm adoptions at each of 1 / 10 / 100 pages. Cold start recorded separately. | **Failed** the 5 ms acknowledgement budget with 22.447 / 23.232 / 21.543 ms p95. All three worst durability times stayed below 12 ms against 50 ms. Reopening and retrying preserved one receipt. `c3a5eb282` moved the write of the future head into preparation and made its immutable decision serve as the recoverable receipt. The following host run measured that change. |
| [49678439280](https://github.com/lince-social/lince/actions/runs/49678439280) · `c17babec7` | Same isolated release host protocol with a prepared pointer and recoverable receipt. | **Failed** 5 ms p95 at 5.322 / 5.147 / 47.337 ms. Worst durability was 5.866 / 5.792 / 642.018 ms. Reopening and retrying recovered one receipt in each of the 303 trials. Context paging and sleeping roles passed. Host tar SHA-256 `b40388e250f81e8d249e6fade11c9fcec5c0b54592b3025d0f2869fd7cf7ee26`. Measurement SHA-256 `b4e3dfd424d58f2cac182afde0d7e85a3bcb16e0224d311032243532357755df`. |
| [49672974695](https://github.com/lince-social/lince/actions/runs/49672974695) · `9c81e41f2` | Isolated release allocator on the same laptop, 500 warm-up and 3,000 sampled steps per run. Five repetitions at 1, 10 and 100 instances. | All 30 decision batches counted zero allocations. All 15 prepared owner trials counted zero allocations during decisions, release and interruption. The allocated checked path remained as the comparison. This run did not pace deadlines. Release tar SHA-256 `e6b68a87b0b2f88342b065701cc7bc29dd7c5dfe30a3860ed4b4130369843c52`. Measurement SHA-256 `326a5dbc9d3b353bb424bbb378d6e506aa7de245b10bdfc47a8cfa4ba9326b2b`. |
| [49670462601](https://github.com/lince-social/lince/actions/runs/49670462601) · `d145adf88` | Mounted interface owner exercise | 473 operations produced paired receipts. Thirteen shortcut and three builder gaps were explicitly reported. A passing test harness did not resolve these gaps. |
| [49674783722](https://github.com/lince-social/lince/actions/runs/49674783722) · `b0431de8d` | Cell owners and optimized studies | 854 of 1,779 declarations had paired Cell receipts in this run, before reconciliation with mounted clients. Estimate, portable model, site and saved-filter fixtures failed. The 32 study pairs replayed. Of 1,118 observations, 1,084 passed, 30 missed and four were unavailable. Learning checks passed but the separate ONNX seed replay failed. |

The first host run used release tar SHA-256 `7f680bbe784453e34897a01c53019d49e734e0978e1d237c18de837707d991e4`. The raw `test-laboratory-geist_host.json` SHA-256 is `92932ea21c76e9a1d0426d3c9d7a0963d1830eeb6fd65966fb485fab29aa670e`. The active budgets for Geist remain unchanged.

## Completed checks

| Scope | Revision | Evidence | Result |
| --- | --- | --- | --- |
| Product compilation | `cb0f6660c` | [Actions build](https://github.com/lince-social/lince/actions/runs/49041077708) | Linked the Linux desktop and Facade, worker and selected test programs. Checked the headless configuration. The later standalone reference link failed. |
| Database compatibility | `93af70185` | [Local populated upgrade](../store/tests/geist_upgrade.py) | Applied all 52 prior migrations and 0053. Verified retained ancestry, consumer progress, event immutability, trigger delivery, rollback, integrity and foreign keys. |
| Example provider protocol | `93af70185` | [Local Unix socket exercise](../laboratory/tests/geist_provider.py) | Verified private socket permissions, framed predictions and decisions, continuation into epoch two, deterministic retries, and refusal of another task's checkpoint and an unknown request. |
| Previous integrated baseline | `8736ee4fb` | [Prebuilt programs](https://github.com/lince-social/lince/actions/runs/49046182194) | Locally repeated all 32 worker trials across 16 stages with matching traces. Of 1,050 comparisons, 980 passed, 66 missed their targets and four lacked a measurement. The separate Laboratory unit run failed chair and linkage checks. |
| Desktop and headless integration | `6d34eec9c` | [Joined build and rendered desktop](https://github.com/lince-social/lince/actions/runs/49109473501) | All 31 regular checks passed, including 539 Rust test cases. Discovery described 666 headless operations and identified 506 client operations. Local inspection with both clients attached reconciled all 1,172 source entries. A private worker resumed training after a process restart, rejected stale requests and completed three epochs. |
| Optimized studies | `6d34eec9c` | [Release integration and learning programs](https://github.com/lince-social/lince/actions/runs/49109473501) | All 26 local tests passed, with matching traces for 32 trial pairs. The chair passed all eight stronger pushes. Of 1,050 comparisons, 984 passed, 62 missed and four had no measurement. The learned swing policies reached 37 and zero of 48 starts respectively. Both recommended the energy controller, which reached all 48. The allocation meter counted no warm decision allocations across 30 batches. |
| Desktop, server and worker | `a27d8c2b7` | [Integration and software rendering](https://github.com/lince-social/lince/actions/runs/49112863754) | All 34 regular checks passed, including 545 Rust tests. Local rendering passed 7 interface cases, 5 Geist cases and 46 additional cases covering save and restart for all 23 study choices. The server completed 3 epochs across a restart and replayed both scheduled events. |
| Prediction and learning | `a27d8c2b7` | Optimized integration, learning and seed programs from the same run | All 27 tests passed. Of 1,100 measurements, 1,034 passed, 62 missed their targets and four lacked a measurement. Supervised policies reached 37, 48 and 48 of 48 starts for seeds 7, 17 and 27. PPO reached zero for each seed. The energy controller reached all 48. |
| Profile comparison | `a27d8c2b7` | Local matrices and mixed worker replay | Each build separately replayed all 32 pairs. All 1,100 measurements agreed across builds. The 38 unequal trace digests included reordered nested JSON keys and differently rounded deflections. Pairing the optimized harness with the desktop worker exposed mismatches in assembly and occupied site replay. |

## Deferred Park measurements

The owner chose to finish Geist in Niri. The physical Park run at 1920 × 1080 and 60 Hz has no pass or failure verdict for this revision. Its absence is accepted for this pass. A future run can use the [display procedure](../../.github/park-fixtures/geist/README.md) and a matching instrumented build in a private profile.

| Deferred until a Park session | What the run would establish |
| --- | --- |
| Paired motion, live controls and showcase workflows | Frame cadence, total and additional Stage CPU and press-to-presentation latency on the real output |
| Generated media, preview and adoption | Source-to-display and input-to-visible time with the actual presentation clock |
| Open and close cycles, idle desktop | Resident and GPU memory at peak and plateau, compositor wakes with and without the scene |

Software rendering, UI actions and headless timing have separate evidence. The controller, allocator, dispatch, SSD, context and worker tests remain in scope. The prior Workspace exceptions and the completed Workspace 110 measurements remain unchanged.

## Workspace reference

Workspace 110 passed on `4d146626ddaba144b592ca2714fb185b106e7efd` with [Actions binaries](https://github.com/lince-social/lince/actions/runs/49558749754). The replay used physical Park on HDMI-A-1 at 1,920 × 1,080 and 60 Hz. Both release and measure completed all 90 intervals across ten workflows, three scales and Cold, Warm and Mixed conditions. Each executed 111,171 steps, 74,448 assertions and 26,528 scripted presses. All 999 durable outcomes matched. No paired interval failed.

The instrumented build met 252,449 of 252,450 observed targets. The worst interval still met 99.048% after allowing for skipped travel slots. The highest interval median Stage CPU was 0.548 ms and the worst scripted input p95 was 31.781 ms. Mixed/Warm peaked at 1.06332× including the 50 ms travel wait and 1.06459× excluding it. Peak RSS was 826,108 KiB in release and 4,574,332 KiB in measure. Both builds had zero visible continuous redraw demand at all 90 rest snapshots. These observations cover scripted Stage receipt to parent flip and instantaneous rest. Physical mouse latency and sustained idle wakeups require separate measurements.

The local paired report is `target/workspace-audit/park/110-verification/spaired.json`. The retained replay and trace archives share SHA-256 manifest `a238ebef3f794b13e6ee16ee056e9a220718a7dc3366a5d04c0ca0fe0cbd271b`. The [original procedure and earlier failures](https://github.com/lince-social/lince/blob/4d146626ddaba144b592ca2714fb185b106e7efd/institute/trails/geist/08a-workspace.lingua) describe the setup.

### Budgets and workflows

Use Linux, i7-1165G7, 16 GiB, Iris Xe and physical Park at 1,920 × 1,080 and 60 Hz. Build and run independent checks in Actions. Verify the downloaded revision and hashes. Use private HOME and XDG directories. Reserve the entire PC for one performance run at a time, with all other local work and downloads stopped.

- Require at least 99% of distinct targets on time on each active output. Count skipped slots during motion and exclude idle gaps. Bound each W01 leg by its press and confirmation, including 240 inward and 180 outward slots. Repeated presentation callbacks earn one credit per target.
- Require median Stage CPU at most 1 ms and scripted input p95 at most 33 ms per workflow interval. Measure Stage receipt to the parent compositor’s flip. Reconcile every expected press with the trace and the visible change. This leaves physical mouse latency unmeasured.
- Require zero continuous redraw sources at rest. After 250 ms without non-clock activity inspect the visible Stage sources. Report any missing counts. Require peak application memory at most 8,192 MiB and Mixed/Warm at most 1.25× for each workflow and scale. Preserve declared overrides in every phase and report process-lifetime high water.
- Keep any failing or unmeasured row open. Compare with its isolated run to identify interference. Retain the per-row evidence alongside the build revision and the fixes it verifies.

| Workflow | What to check while other work continues |
| --- | --- |
| 15.W01 · Personal place | Travel out from the ball and back, edit a landmark and reopen with the same selection, dimensions and placement. |
| 15.W02 · Shared place | Use two local identities with separate edit and visit grants. Go offline, revoke and reconnect. Check restricted data and duplicate edits stay absent. |
| 15.W03 · Specimen and operations | Edit a specimen and accept an inventory change independently. Reopen each and verify its own revision and receipt. |
| 15.W04 · Delegation and focus | Continue a saved Fiote edit by hand, focus the pinned view and reconcile the resulting edit with its receipt. |
| 15.W05 · Character | Pose, annotate, simplify and walk the same character. Verify the anchor and private annotation policy survive the transition. |
| 15.W06 · Functional devices and board | Repair a layout and check terminals, 3D housing, sensor and lamp against the same revision. |
| 15.W07 · Exploration | Enter, operate and leave an object. Check relative motion, camera, restored focus and unchanged outside objects. |
| 15.W08 · Reusable objects | Reuse a lamp, hatch and pulse appearance. Edit an exposed control and compare the unchanged copies. |
| 15.W09 · Observation | Use two independent local fixture feeds. Inspect one under a restricted grant and revoke. Check attribution and resource release. |
| 15.W10 · World data | Align and replace a region, reuse a fragment and reopen offline with both sources credited and edits intact. |

### Accepted performance exceptions

The owner closed both stages on December 13, 2026. These exceptions apply only to the measurements below. The limits for 110 remain unchanged.

- 112 · The mounted terminal, collisions, pinned call, playback, input, focus, exit, discard, remount and client exit passed on the 1,366 × 768 laptop display. In Actions build 49158780689, all 29 scripted presses reached the display at 30.75 ms p95. One slow frame at call startup left 81 of 82 targets on time, below 99 %. The owner accepted that startup miss. The later short-list draw fix in 30eaef914 passed pixel comparisons on Iris Xe. The timing above predates that fix.
- 005a · At the 16,384-card limit, the physical 1,920 × 1,080 trials at 60 Hz delivered 1,199–1,200 of 1,200 frames on time. The owner accepted 1.10–1.15 ms median Stage CPU against 1 ms. The portable release in Actions run 49168694232 measured 1.125 ms and the laptop-specific build measured 1.104 ms. Dense replay in 67e33844d preserved every pixel across 16 redraws on Iris Xe, including movement, panning and restoration.

Only revisit these two observations if related Geist work already exercises the same path or reveals a regression. Neither requires a separate optimization or timing run.

## Repeat the checks

Use the [integration workflow](../../.github/workflows/geist.yml) and the [download instructions](../../institute/trails/geist-reference/16-verification.lingua) with the exact revision. Run from that revision's sources. The runner verifies the binary hashes before any relocation. Extract a fresh copy for each relocated run. Each evidence directory must be empty and under `target/`.

The regular bundle includes the desktop executable with Facade, a separate server executable built without interface features, the bounded worker, native tests and reference programs. The full run exercises the desktop and server independently. The `worker` case submits a training block over a private socket, restarts the server, then verifies retry, isolation and completion. The `scheduler` case enables a finite schedule from a command, checks both ticks under `--serve`, reopens the Cell and replays both tickets. The software-rendered desktop run in Actions checks the pixels skipped by the null host.

The default `acceptance` run builds the optimized worker and meters alongside the regular suite. To build the separate release bundle and skip both comparisons, set `acceptance=false`, `separate_measurements=true` and `measurement=false`. Extract the matching `geist-release-REVISION` artifact in its own directory. Use the same runner with `--performance --only test-laboratory-geist_seeds` in CI. Run the controller, allocator, host and dispatch separately with `LINCE_GEIST_EXCLUSIVE=1`, `--performance` and one `--only` selection per process. The manual workflow's measurement option also supports one combined bundle. Compare elapsed times only with the host, build profile, sample counts, deadlines and scheduler conditions recorded.

Controller timing takes about 105 minutes. The dispatch comparison can take several hours. On the Linux reference machine, keep it connected to power and prevent automatic suspension for the duration of each measurement. With systemd, a process-scoped inhibitor releases automatically when the command exits. Use a fresh verified copy of the suite each time.

```sh
LINCE_GEIST_EXCLUSIVE=1 systemd-inhibit --what=idle:sleep --mode=block \
  --who=Geist --why='Keep the isolated benchmark awake' \
  python3 -IB crates/laboratory/tests/geist_product.py "$optimized_bundle" \
  --performance --only test-cell-geist_dispatch --revision "$revision" \
  --output target/geist-dispatch --relocate
```

### Compare the actual executables

In Actions, use a full run's `matrix.json` as the reference. Run the optimized programs against the desktop executable as well as their own worker. The reference and the executable must come from the same revision. For a local machine that needs relocation, use a fresh extraction of the optimized bundle and pass `--relocate` once. Supply the path to a runnable desktop program.

```sh
python3 -IB crates/laboratory/tests/geist_product.py "$optimized_bundle" \
  --revision "$revision" --full --only test-laboratory-geist \
  --worker "$desktop_program" --compare-matrix "$full_report/matrix.json" \
  --output target/geist-cross-profile
```

The comparison checks inputs, authority, seed, trace digest, step counts, feasibility, replay and every measured field. The two programs may take different amounts of wall time. Preserve both matrices with any mismatches.

The full run also opens each study twice using separate desktop processes with a shared, isolated Cell for each pair. To repeat the study checks with painting enabled on a machine with a software renderer, run the following after the regular interface suite.

```sh
python3 -IB crates/laboratory/tests/geist_studies.py "$desktop_program" \
  --training "$full_report/training-labels.json" \
  --host headless --output target/geist-rendered-studies.json
```

### Private placement timing

Run the `placement` lane of the [focused workflow](../../.github/workflows/geist-focus.yml). Download its `focus-placement` archive with the [verified downloader](../../.github/scripts/geist_download.py). Set `placement_bundle` to the fresh `payload/programs/geist-suite` directory. The release harness uses the desktop from the same build as its worker. Give this trial the machine to itself.

```sh
LINCE_GEIST_EXCLUSIVE=1 python3 -IB crates/laboratory/tests/geist_product.py "$placement_bundle" \
  --placement --revision "$revision" --output target/geist-placement --relocate
```

Read `test-interface-lince_interface.json` together with the log. Time one cold press separately and keep all 100 warm presses in order. The 95th fastest warm press must reach a painted footprint with a verified hit target within 100 ms. Each press goes through the worker. A separate workflow records refinement, dynamics, adoption and reopening. These are private mounted previews. Physical scanout remains deferred.

### Private file playback and memory

Use a fresh copy of the same optimized `focus-placement` suite, under a scratch profile. Run by itself in a new output directory.

```sh
LINCE_GEIST_EXCLUSIVE=1 python3 -IB crates/laboratory/tests/geist_product.py "$placement_bundle" \
  --media-memory --revision "$revision" --output target/geist-media-source --relocate
```

A fresh child reads four distinct 1080p GIF frames, a 1,024 by 1,024 PNG and 19,200 stereo PCM16 frames. Decoding those inputs once requires 37,448,704 bytes. The 24 delivery windows and ten reopens all use that same denominator. Peak resident growth from just before opening through release must stay within 149,794,816 bytes. For open and closed states independently, the maximum of the final six readings may exceed the first four's maximum by at most 25%. At startup, on open, after each delivery, on close and at final release, keep the running maximum of both `VmRSS` and `VmHWM`. A lower reading after release cannot replace an earlier peak. The report retains the source hashes, output frames, PCM and pulse counts, reservations, peak and individual readings. This path has no renderer or remote processor.

### Isolated host profiles

On the reference machine, use the verified optimized suite for the three host cases. To check a host fix ahead of the full build, dispatch **Geist focused verification** with `lanes=["host"]` and download `focus-host`. Compare the recorded host executable hash with the optimized integration bundle before attributing the result to both. Keep the output on the local SSD under `target/`. The runner places the private adoption branch under the same directory so that commits exercise the actual disk. Use a fresh extraction when relocating the shipped loader. Run each profile on its own while the other agents and downloads are idle.

```sh
LINCE_GEIST_EXCLUSIVE=1 python3 -IB crates/laboratory/tests/geist_product.py "$optimized_bundle" \
  --performance --only test-laboratory-geist_host --revision "$revision" \
  --output target/geist-host --relocate
```

The report retains raw observations for 100 warm reads at each population and 100 warm adoptions for each payload size, with cold work separate. The kernel test checks the idle minute, dispatch and cancellation. The display driver measures visible response and additional frontend wakes separately. The regular CI run also validates the sample counts, page limits, clock and recovery without applying hardware latency thresholds.

## Reading the results

The standalone checks use isolated data. The provider result covers the shipped Python example. A successful training and deployment through a Cell requires the separate headless journey. Hardware timing requires the specified reference host and workload.

The [combined runner](../laboratory/tests/geist_product.py) records the exact revision, individual Rust case verdicts and log digests. The full run retains the worker matrix with the tested authority, input and trace digests, seed, elapsed time, expected values, tolerances and outcomes for each trial. Review the measured rows before closing a point. A passing protocol test may contain an infeasible design or a controller that missed its target.
