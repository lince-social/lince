# Stage 005a — handoff note (agent, 2026-12-05)

Notes beside `005a-re-base-the-plan-and-its-proofs-on-the-engine.lingua`, which agents do not edit.
The stage is **not passed**: one replayed flow fails until its repair is verified, and the owner's
physical Park baseline is still to take.

## How to replay

```bash
cargo xtask workspace showcase <new-directory>
cargo xtask workspace baseline <new-directory>
cargo xtask workspace paths
```

`showcase` runs the driver's `workspace` cases (`crates/interface/cases/workspace-*.case`), one
process each, with a scratch HOME and XDG folders. `baseline` runs the B46 workloads with
`stage-proof` on the headless host, release profile, at 1, 10 and 100 times their counts
(`--profile fast` for the comparison run; `--scales` to choose). Both set CI's rustc wrapper
(`-Zhigher-ranked-assumptions`) when the environment has none: without it `engine` does not
compile, and the development shell does not set it.

## RB.T01 — the flows of stages 001 to 005

Last replay: 2026-12-05, revision `db46180f8` plus the uncommitted 005a changes, null host.

| Stage | Flow | Case | Result |
| --- | --- | --- | --- |
| 001 | A Sand hit and dragged in edit mode | `workspace-showoff.case` | Passes |
| 001 | Area attraction, collision and settling of the three pebbles | `workspace-showoff.case` | Passes |
| 001 | Isolation of a second workspace | `workspace-showoff.case` | Passes |
| 001 | Idle: the program comes to rest | `workspace-showoff.case` | Passes (no frame for 250 ms); wake-ups in RB.T03 |
| 001 | The queued physics toggle | `workspace-physics-toggle.case` | **Failed**; repair coded, not yet verified (below) |
| 001 | The gravity note ("Raise Y and release", 3D) | — | Not rebuilt in the replay |
| 002 | Two placements of a part, a local move, undo and redo, save, reopen in a new process | `workspace-scene-saved.case`, `workspace-scene-reopened.case` | Passes |
| 003 | A Room member linked to a placement, a pointer drag, undo | `workspace-bracket-example.case` | Passes, after two repairs (below) |
| 004 | An accepted edit with its receipt; a lost reply and a retry; a held measurement | `workspace-bracket-example.case` | Passes |
| 005 | A definition imported beside a conflicting revision, with no network | `workspace-definition-import.case` | Passes |

The Showoff controls left behind are rebuilt in the Scene document inspector, with the old
captions, and show only in the Showoff: "Try the bracket example", "Browse the example parts
library", "Publish a copy and interrupt its reply" (then "Retry the same request") and "Hold a
distance measurement" (then "Finish the held measurement" or "Cancel the held measurement").

### Repairs

- **File picker off the screen** (`crates/workspace/src/lib.rs`): the picker was declared in
  Stage workspace 0, so from any other workspace (the Showoff) it covered nothing and sat at that
  canvas's origin; Save could not choose a folder. It is now declared in the requester's
  workspace, else in the one the first output shows. Verified by the bracket case.
- **The example's link took no Record** (`crates/interface/src/scene_doc.rs`): the bracket carries
  an attached Record identity; without it the first drag was refused ("The canvas Record binding
  differs from the linked placement"). The example now takes it from the placement's
  `record-properties.uid` setting. Verified.
- **Physics toggle** (`crates/stage/src/stage/cards.rs`, not yet verified): after turning a
  workspace's physics off and on, the Showoff's pebbles stayed ordinary elements, so the Area no
  longer moved them (the case's control step, before the toggle, passes). The Stage now looks at a
  workspace's Area bodies again when its physics switch changes. Why the pebbles stop being
  bodies when physics goes off was not found; with physics off, a pebble moved by hand goes back
  to its place on release (`drop_result_rows` restores the rows a press lifted), which is left
  for the owner to judge.

### Driver additions (for these cases)

A run's cases share a scratch HOME and XDG folders inside the driver's own directory; `folder
"…"` in a case's head makes a folder there; a target name or a value ending in `*` matches by
prefix; states `showing N` (matches on the output), `still S` and `moving`; the step
`right-drag`. Cases press a Sand's body, not its text: in edit mode a left press on text goes to
the content (`crates/stage/src/input/gesture.rs`), and a press within 12 px of an edge resizes.

## RB.T02 — commands

`showcase`, `baseline` and `paths` exist. `paths` passed: 335 Records, 303 code paths, none
missing. The architecture Record's name table and the folders of its retired names are exempt.

## RB.T03 — baseline

Release profile, headless host at 1920 × 1080 and 60 Hz, inside the running session, scratch
profile. The Stage code measured is the committed one (built before another session's
uncommitted Stage edits). Figures and failing targets are in
`institute/fixtures/workspace/stage01/profile.json` (`baseline_2026_12_05`), reissued with the
architecture's budgets.

| Workload | Frames on time | Stage CPU / frame | GPU p50 / p95 | Resident peak | GPU memory |
| --- | --- | --- | --- | --- | --- |
| 1,000 cards, 2,000 links | 96.8 % | 0.63 ms | 2.07 / 6.38 ms | 101 MiB | 46 MiB |
| × 10 | **58.1 %** | **4.04 ms** | 3.03 / 8.06 ms | 78 MiB | 49 MiB |
| Text-dense pan | **78.4 %** | 0.46 ms | 8.20 / 14.13 ms | 64 MiB | 54 MiB |
| × 10 | **73.4 %** | 0.47 ms | 8.72 / 15.30 ms | 74 MiB | 62 MiB |
| Fly-through (1 s only) | 98.3 % (59/60) | 0.37 ms | 3.65 / 7.68 ms | 551 MiB | 151 MiB |
| One program window | 99.3 % | 0.29 ms | 0.11 ms | 95 MiB | 67 MiB |
| Ten program windows | 97.9 % | 0.06 ms | 2.64 ms | 369 MiB | 259 MiB |

Press to flip: 20.9 ms at p95 (budget 33 ms). The Stage at rest: no frame and no wake-up. The
whole program at rest (debug build, null host, fresh fixture Cell): about **3.6 wake-ups a
second** — `backend` 2.8, `trim` 0.7, `content` 0.1 — so the figure of about 3 is current, not 309;
the sources inside `backend` are not named yet.

Failing today: frames on time (cards, the pan, ten programs; owner `crates/stage`; the pan is
GPU-late), and scale (cards at ten times: the Stage thread's per-frame work grows with the whole
scene).

## Remaining

- Verify the physics toggle repair (`workspace-physics-toggle.case`).
- The owner's baseline in a physical Park session, beside these nested figures.
- `baseline --profile fast` for the comparison with November, and the scaled runs coded on
  2026-12-05 (cards and text at 100 times, the fly-through for 20 s at 1 and 10 times through
  `stage-proof --h2-scale`); the fly-through and the program windows are not run at 100 times
  (memory the owner's session shares).
- Name the sources of the backend's wake-ups at rest.
- The bundled Protein filter case counted a second "Title" label below the Castle's fold (from the
  Protein Castle changes of `ff9d88323`); it now counts the labels on the output (`showing 1`).
  Not re-run.
- The stage card's handoff line and completion boxes are the owner's to fill in the `.lingua`.
