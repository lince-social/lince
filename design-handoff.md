# Fiote redesign: handoff

This picks up the Fiote refactor from [institute/trails/design/Fiote.md](institute/trails/design/Fiote.md) (F1 to F4), as of 12-18. The previous agent stopped here on the owner's instruction.

## Where the work is

- **Branch `fiote-cell` on origin.** The last commit is `09f53812b` ("Take a changed filter's rows at once; one field height per preset"). It holds the whole refactor in cycles: 445a25b9e, 2e1b0e02b, 30e5675d1, 09f9dc9fe, bbb5f81dd, 3a8ca228f, ab956c72c and 09f53812b.
- **Merged into main on 12-18.** origin/main merged into `fiote-cell` without conflicts (Cargo.lock merged automatically), and the result was pushed as main. Continue on main, or on a new `fiote-*` branch from it so `fiote.yml` runs.
- **The owner's local checkout** is on `main` at `cb036f245`, behind origin, and the same Fiote edits sit in its working tree uncommitted. Two rules there:
  - Never commit `AGENTS.md`; it carries an uncommitted line of the owner's.
  - Don't reset or overwrite that working tree.
- **How commits were made:** from working-tree files onto the branch, without touching local main. The script (`pick-commit.py`) lives in a scratchpad that may be gone; it wrote a tree from the working-tree files that differ from local HEAD, on top of the branch tip.
- **Files changed both upstream and here:** Cargo.lock, crates/interface/src/driver.rs, driver/case.rs, driver/run.rs, driver/suite.rs and store.rs. Those were 3-way merged (`git merge-file`: base HEAD, ours the working tree, theirs the branch tip). Since the merge, work from a checkout of origin/main.

## How it is built and tested

- **No local cargo.** Every build and test runs in Actions: `.github/workflows/fiote.yml` on any push to a `fiote-*` branch, running `.github/test-fiote.sh`.
  - The parts are `check`, `cell`, `coverage`, `castle`, `interface` and `cases`.
  - A newer push to the same branch cancels the older run; use another `fiote-*` branch for parallel runs.
- **The cases part** runs the 11 `crates/interface/cases/fiote-*.case` with `lince-interface drive --host null`. It uploads the artifact `fiote-interface-<sha>`: the debug `lince-interface` and `fiote-cases.json`.
  - A case reports every failing step; it does not stop at the first.
  - New cases must be listed in BUNDLED in `crates/interface/src/driver/suite.rs`.
- **Running the binary locally:**
  - Download it with `gh run download <run> -R lince-social/lince`.
  - Patch it with `nix-shell -p patchelf`: copy `--set-interpreter` and `--set-rpath` from any locally built Lince binary.
  - Run it with a scratch HOME and scratch XDG_* folders, with WAYLAND_DISPLAY and DISPLAY unset. Never use the owner's `~/.config/lince`, `~/.local/share/lince` or `~/.local/state/lince`.
- **Pictures:** use `--host headless --pictures DIR` with `LD_LIBRARY_PATH=<nix vulkan-loader lib>:/run/opengl-driver/lib`. Run the four walks `institute/trails/design/evidence/fiote/look-{dark,light,pink,moss}.case`, which give 13 snapshots each, 52 in all.
- **Working method** (the owner's): code everything, run one test that covers everything, collect every failure, fix them all in one batch, then rebuild in Actions; repeat. No legacy paths and no compatibility shims.

## State: what passes

**Actions run 50337414436 on `09f53812b` (cycle 6, the branch tip): every part is green.** That includes all 11 Fiote cases, `fiote_history` among them. Earlier runs, for context:

**Actions run 50330707917 on `ab956c72c` (cycle 5):**
- check, cell, coverage, castle and interface: all green.
- cases: 10 of 11 pass. `fiote_history` fails at line 55: after **Clear filter** the list stays at "0 threads". This bug predates cycle 5 (it fails 2 of 3 runs on the cycle 4 binary too), and cycle 6 fixes it in `session/sidebar.rs`.
- The tour, 446 steps through every part of the plan with a scripted local provider, passes.

**Local GPU walks** on the cycle 5 binary pass in all four presets.

**Picture review of cycle 5** (`review-c5.md` in the old scratchpad): 0 blockers, 1 visible and 9 nits. Cycle 6 coded fixes for all of them except M10, which was accepted (see below).

## What is left

### 1. Check cycle 6's pictures: 9 fixes not yet seen

Cycle 6 compiles and passes every test in Actions; the `fiote_history` fix in `crates/fiote-castle/src/session/sidebar.rs` holds. Still to do: download the artifact `fiote-interface-09f53812b…` from run 50337414436, re-run the four look walks, and check that cycle 6 fixed these:
  - **D12:** Instructions caps at 6 lines and the "More below: scroll inside Instructions" note shows, from `overflows` in `settings/fiote.rs`.
  - **M5:** fields, combos, pickers, To, In and Message are one height per preset, from `settings::parts::value_height` and `boards single::field_height`. Before this, pink measured 34 to 41 and moss 34 to 38.
  - **D6:** a section after a button row starts at the usual distance (`settings::parts::last_buttons`), in Advanced and in Thread details' Folders and Who answers.
  - **D7:** placeholders are `PLACEHOLDER` mix 10, in Settings, New thread and the boards composer.
  - **E1:** the Who answers repair buttons sit on the text column.
  - **E2/E3/E4:**
    - one wording, "Off · Needs a provider" (`Lacks` in `session.rs`);
    - the no-account moment is one sentence and one button again;
    - the … popover no longer overlaps the text.
  - **E5:** "N more not installed ›" sits on the column (`parts::list_end`).

### 2. Known open defects, not yet fixed (small)

- **`quiet_combo` in `crates/fiote-castle/src/session.rs`** (around line 573) reads `w.layout_of()` and then sets it back. `layout_of` returns the already-scaled layout, so the combo's gap is scaled twice in presets whose padding ratio isn't 1. Build the layout fresh instead, as `settings::parts` now does.
- **`MARKER` and `MARKER_GLYPH`** (the 12 px "▼") are duplicated in `settings/parts.rs` and `session.rs`. Export one.
- **D5:** whether the Voice text buttons reach a 30 px target can't be seen in a still picture; check it with a `tree` step.
- **Item 25:** "Use Fiote's settings again" was never captured, because it only shows when a thread has its own choice. Add a look step that makes one.
- **Animated GIFs with transparency** still draw on the dark media backdrop. This is outside Fiote. Mark their `MediaSource` `.transparent()` in `crates/interface/src/adapter/media/video.rs:129`.

### 3. Accepted, or outside the refactor

- **M10:** placing the Sand pans the view about 100 px at 1600 × 900. The Sand (420 wide, 24 gap) doesn't fit on either side of an 880-wide Castle, so `bring_into_view` (`crates/interface/src/adding.rs`) pans by the least amount, as the plan wants: beside the Castle, never over it.
- **Engine-wide, not Fiote's:**
  - N25, the Sand or Castle edge;
  - the bottom toolbar;
  - the accent frame;
  - a small grey triangle in the bottom-left corner of every capture.

### 4. Not run (needs this machine or a person)

Fiote.md's F4 "Evidence, 12-18" section lists these. None was run:
- the signed-in trial with a real account;
- faces moving within their redraw budget, and reduced motion (both need a session that draws);
- a peer's writing signal;
- the asking strip (permissions, questions);
- the workspace rehearsal through a real provider;
- a Park session.

Stage B acceptance and the Organ pilot are the owner's.

### 5. Merge into main: done

`fiote-cell` and origin/main were merged on 12-18 without conflicts. Further Fiote work goes on a new `fiote-*` branch from main, so Actions runs it, and merges back the same way. Leave `AGENTS.md` out of commits; it carries the owner's uncommitted line.

## Where things are in the code

- **Castle UI:** `crates/fiote-castle/src/session.rs` (Panel, `Lacks`, combos, popovers, placeholders) and `session/`:
  - `sidebar.rs`: thread list, search, filters, the hover hold;
  - `new_thread.rs`: To, In and the can't-answer mark;
  - `conversation.rs`: header, activity line, no-account moment, Stop;
  - `details.rs`: Thread details' five sections;
  - `faces.rs`: faces, tints and the contrast test;
  - `usage.rs`;
  - `settings/`: providers, fiotes, fiote, voice, permissions, advanced, and `parts.rs` with the shared sizes, `value_height`, `last_buttons` and `PLACEHOLDER`.
- **Composer and messages:** the boards threads kit, `crates/boards/src/threads/` (`composer.rs` single mode, `message.rs` "Waits for", and `mod.rs` with `ThreadAgent::waits`/`stop` and receipts by record id).
- **Backend:** `crates/cell/src/fiote.rs` (Host, `live_digest`, `thread_digest`, the change counter) and `crates/cell/src/fiote/`:
  - `threads_view.rs`: rows, Stopped and Waiting, recipients;
  - `talk.rs`: Fiote-to-Fiote talk, at most 4 replies per human message;
  - `tests/`.
- **Wire types:** `crates/fiote/src/config.rs` (Status.waiting, Participant.waiting and failure).
- **Request map:** `crates/fiote/tests/castle_ledger.rs` maps every request to a control.
- **Adapter:** `crates/interface/src/adapter/fiote.rs`, watches that wake on change signals only.
- **Scripted provider:** `crates/interface/src/driver/provider.rs`, used by `provider scripted` in cases.
- **Portrait:** `crates/interface/src/fiote/character.rs` (transparent media).
- **Plan and evidence:** `institute/trails/design/Fiote.md` (F4 "Evidence, 12-18") and `institute/trails/design/30-Direction.md`, the field guide, now describing the shipped navigation.
