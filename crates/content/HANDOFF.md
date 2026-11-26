# Content and components: hand-off

The Content workstream of the new interface core owns `crates/content` (the Content thread:
reactive core, rows, layout, text, encoding, the Record store, accessibility, the test protocol)
and `crates/components` (the built-in tools on it). Decisions are in
[`DECISIONS.md`](DECISIONS.md) (C-01…); the guide for building a tool is
[`../components/PORTING.md`](../components/PORTING.md). The design is the clean-room reference
in `.agents/reports/interface-architecture/` (`04-tuned-architecture.md`, `04a`–`04d`, `05*`).

## What it is

Two interaction threads (`04`): the Stage (input, placements, scene, clocks, GPU) and Content
(components, layout, text, encoding). Content builds the rows of the items the views ask for
(Live demand), lays them out, encodes them into prims in the Stage's arena and publishes one
transaction per turn; the Stage applies it whole. Content never knows positions, never runs per
frame, and never touches the GPU, the backend or the file system (`05x`): data comes through the
bus (`bus.rs`), the Program translating to and from the backend.

| Module | What |
| --- | --- |
| `reactive` | signals, memos with equality cut-off, effects, scopes, events with boundaries |
| `rows`, `style`, `template`, `list` | the node table, interned styles, compiled templates, virtual lists (uniform and measured, anchored) |
| `layout` | five linear passes, clean subtrees skipped |
| `text` | the word cache (Parley-shaped at a reference size; words with digits set from pieces), colour spans on labels and paragraphs, monospace lines on a cell grid, editable fields (Parley's editor), text sessions |
| `code` | the code view: uniform lines in a virtual list, read from the tool's text, caret and selection by column |
| `image` | pictures: decode on workers at the size shown, slots, versions, release |
| `jobs` | work on two workers, its result back on the Content thread in a later turn |
| `term` | the terminal: the emulator's own grid published into a shared screen (a publication number per ring row), a view's copy of it taken at the Stage's frame callback while Live, rows drawn straight from cells (`text::CellTable`); the history the Stage scrolls back through (rows only while scrolled back); the grid size that fits the view; clusters shaped once |
| `markdown` | a body cut into blocks with stable ids (pulldown-cmark), shown as rows: a card's column of blocks, a long body's measured virtual list |
| `encode` | owners and chunks, hit maps, the summary chunk, publication |
| `store` | the Record store: cells, overlays and receipts, text sessions, subscriptions, receipt states, fetches |
| `place` | placements of data-bound views (spawn, arrange, Areas and their rules) |
| `access` | the AccessKit tree, the test index |
| `harness` | the stage double and the test protocol (find, click, text, press, wait, readable) |
| `view_state` | per-item state kept apart from rows |
| `content` | the thread: turns, demand, input, Dynamics' events, the real loop |

`crates/components`: the Record card and template cards (`card`, descriptions as Markdown blocks),
the Protein Area (`protein`), the Todo (`todo`), the Kanban (`kanban`), the code editor
(`editor`: sideways scrolling, find), the terminal (`terminal`), user compositions
(`composition`, each in an isolating Area of its own), custom Castles (`castles`), the Organ
library (`organ`); `Tools` installs them for the Program.

## Round 4 (2026-11-26): what was added

- **The terminal's basics** (C-81–C-84): the grid follows the view's box (`World::terminal_on_size`;
  the tool resizes its session, the program is told through the pseudo-terminal); the history
  (10,000 lines, shared `Line`s) the Stage scrolls back through — history rows exist only while
  scrolled back, so a flood or a prompt pays nothing for it; new lines, a key and a paste come
  back to the end; Shift+Page Up/Down scroll 10 lines; clusters (combining marks, variation
  selectors, zero-width joins) are one cell shaped once per view; the emulator keeps the
  alternate screen apart and erases the history on `CSI 3 J`.
- **Chunk ranges by size class** (C-85): constant-time allocation and return of the ranges every
  re-encode takes and gives back.
- **CC11–CC13 of compositions**: a composition's own isolating Area (C-86, with the one-off wire
  edit `AreaDef::immunity`); `World::poster()` and custom Castles' model and library (C-89; the
  Program does the files); the Organ library of Sand components (C-91; saving waits for the
  Backend's allowlisted `create-record`, packages for its `SandPackage` operations).
- **Markdown blocks** (C-88): card descriptions as blocks; `card::body_document` for long bodies.
- **The editor**: the columns follow the caret (C-87); find with Ctrl+F on a worker (C-90);
  saving a granted file, guarded by the hash of what was read (C-92, the Backend's shapes).
- Also: `World::item_size` (tracked), `World::set_ext`/`ext`, `World::mono_face` (the Program sets
  its monospace face), `World::rich_label`, `World::mono_label`, `World::scroll_tos` for plain
  scroll nodes.

## State (2026-11-25, round 3; round 4 above)

Built and tested: everything in the table above, the four tools, the real-Stage input path
(keys, input method, resize, pointer, wheel), placements on the real Stage (Grid, Groups, Graph
through Dynamics), Dynamics' rule writes and Area status, the bus change (actions, receipts as
tracked states, fetches), the interface-control items (commands, shell events, roles, the focus
ring, element APIs, picker paint), elements Content declares itself (item blocks, `declare`,
`pin`, `fill`, `set_layer`, `camera`), builds scheduled newest-first and gathered into fewer
transactions with a promotion dwell for moving demands only, pictures, colour spans, the code
view, jobs, copy and paste for any node, value controls and tooltips for the Stage to move and
place, the terminal (published screens, taken at the Stage's frame callback, rows drawn from
cells: C-74–C-76); in components the code editor, the terminal (a VT emulator per session) and
user-authored compositions (checked on a worker, compiled, built as rows; one hears the boards'
calendar and drives another on the real Stage).
129 tests and 2 ignored (`cargo test -p lince-content -p lince-components`; the ignored ones are
measurements).

Measured (the measuring lock, reference machine, debug of the content crates unless said):

| What | Figure | Conditions |
| --- | --- | --- |
| Build one template card | median 22.4 µs Content time (spread 5.5) | 200 cards from one template, `examples/headless --measure`, 03:13 |
| One keystroke in a field | median 27.2 µs, p95 39.2 µs | the same run |
| 20,000-row list | 76 rows exist; 1,975 rebinds from the pool; no blank frame | the same run |
| 1,000-card relation view | median 5.81 ms Content time (spread 3.65) | `components/examples/measure`, scale 0.45, 168 built, 10:00 |
| A typed edit reaching N cards | 29.6 / 67.3 / 437.5 µs per key for 1 / 10 / 100 cards | the same run |
| 20,000-row list, 400 wheel steps of 240 px | median 119–124 µs, p95 160–174 µs per step (was 257–290 and 315–520 before C-64); 40 computations per step; 91 rows exist, no blank frame | `examples/load`, fast profile, the lock, 22:50; three runs; ambient load 7.5 (the desktop's own programs), governor powersave |
| 5,000-paragraph document read upward | median 0.3–0.4 µs, p95 268–427 µs per step; 764 anchoring corrections | the same run |
| Typing into a field, 1 item live / 1,001 items live | median 39–43 µs / 41–42 µs per key, p95 69–73 µs; 1 computation per key; of a turn, publish 11–12 µs, the rest under 1 µs; the remainder is the field's own editing | the same run (with 1,001 items it was 54–56 µs before C-63) |
| 1,000 cards on a zoom sweep, 100 steps | median 2.8–3.0 µs, p95 21–30 µs per step, the step that builds the most 3.1 ms; 357 built, 0 released | the same run |
| Memory per live template card | 5.6 KB (two properties; 3 signals per card) | the same run |
| Code editor, 400,000 lines | 113–121 µs per keystroke (p95 178–199), 1 line read; a line break 214–246 µs; a one-line scroll 0.2 µs; a jump 321–780 µs; the syntax worker 29–57 µs per keystroke, off the thread | `examples/load`, fast, the lock, 19:29 (after C-71) |
| A composition hearing "Date selected" and driving another | 6.5–12.2 µs per event, both answering; the two documents checked and compiled on a worker in 8.5–16 µs; 8.6 KB per counter composition | the same run |
| An item of 50 parts built | a built-in template 46–53 µs, a composition 55–64 µs (about 1.2×) | the same run |
| 200 pictures by source landing at once (`World::image_source`; one item, 20 × 10 at 84 × 63; 320 × 240 PNGs) | median 22.5–23.0 µs of Content time per landed picture, from the answer to the decoded version sent and drawn; all 200 sent in 86–90 ms; decoding on two workers | `examples/load pictures_landing`, fast profile, the lock, 22:42; three runs; rustc on about one core, load 2.6–2.8, CPU 2.5–2.9 GHz, GPU busy under 1 %, package 94–99 °C |
| Typing in a field with a turn-end hook set, and without | median 33.4–37.8 µs (p95 57.3–63.4) with, 35.2–38.5 µs (p95 56.7–64.8) without, per key | the same run |
| A terminal of 213 × 60 flooded for a second (the double answers frames at 60 Hz) | 58 takes (one per vblank); median 190–193 µs, p95 206–234 µs, max 708–870 µs of Content time per take (take and layout 25–26 µs, encoding and publication 161–164 µs), every row new each take; the program at 30–33 MiB/s. Was 116–120 reads at 2.4–3.0 ms (p95 7.6–14.5 ms) | `examples/load terminal`, fast profile, the lock, 21:12; three runs; measured while others compiled (wait-quiet found no quiet 30 s in 10 min; rustc at about six threads, load 6.5–9.1, CPU 2.8–2.9 GHz powersave, GPU busy 8–12 %, package 93–94 °C) |
| The same terminal idle at its prompt for a second | 0 publications, 0 takes, Content had work at 0 of ~1,000 checks | the same run |
| One line printed at a time (a one-line scroll) | median 19.0–20.5 µs, p95 22.6–26.1 µs, max 38.3–50.7 µs of Content time per take, frames answered at once; 2 rows copied (the new one and the cursor's) and 58 moved per take | the same run |
| Key to echo on screen, through the real Stage and Content's loop (an echo thread in place of the program and its pseudo-terminal) | 60 Hz each key just after a vblank: p50 16.7 ms, p95 16.7 ms, mean 16.7 ms; 60 Hz keys at random phases: p50 12.1 ms, p95 20.2 ms, mean 12.2 ms; 144 Hz each key just after a vblank: p50 6.9 ms, p95 7.6 ms, mean 7.0 ms; 144 Hz keys at random phases: p50 6.1 ms, p95 10.5 ms, mean 6.3 ms (a period is 16.7 / 6.9 ms) | `null_stage terminal_echo_latency`, fast profile, null host, the same lock; 150 keys per mode, one run each |
| A flood on the real Stage at 60 Hz, Content's real loop | 158,180 lines in a second made 116 transactions (a take and the next frame's request per vblank); at rest Content woke 0 times in 500 ms | `content null_stage a_terminal_is_taken…`, fast profile, the same lock |
| 1,000-card relation view on the real Stage and Dynamics, over 40 s | plain queue: 207 items built, 85 released, 345 turns, 104 ms busy; newest-first, gathered, 100 ms promotion dwell: 70 built, 0 released, 282 turns, 180 ms busy (busy time is noisy here); transactions stop within the first seconds after the dwell, while the Stage still composes 200+ frames/s at 40 s (the layout keeps moving) | debug, null host, `relation_view_timeline`, loaded machine, 21:25 (not under the lock) |

## Uncommitted or half-done

Round 4: nothing uncommitted at the last commit. Not built yet: a contact's packages in the
Organ library (the Backend's shapes are in main's message of 26 November: `sand-packages`
catalogue, `sand-package` by row id, `receive` by row id; permissions shown before receiving);
nearest-centre builds beyond the Stage's demand order (C-60 already builds the newest demands in
the order the Stage sent them, which DS-22 makes nearest first); the terminal's encoding is
still above `05b` §8's ~120 µs per full screen (see the figures).

Round 4 figures (the measuring lock; fast profile; reference machine under heavy load from
other workstreams' builds — wait-quiet found no quiet 30 s in 10 min — rustc at about five
threads, load 13.4–14.6, CPU 2.9 GHz powersave, package 93 °C; three runs each):

| What | Figure |
| --- | --- |
| A terminal of 213 × 60 flooded for a second (`examples/terminal flood`: a feeder thread plays the emulator, ~0.9 million lines a second, the double answers frames at 60 Hz) | 58 takes; median 175.9–178.6 µs, p95 195.7–223.7 µs of Content time per take (take and layout 24.5–26.9 µs; encoding and publication 146.0–147.9 µs, p95 161.5–189.0); 60 rows copied per take; the history full at 10,000 lines, 0 history rows made. Round 3: 190–193 µs, encoding 161–164 µs, under load 6.5–9.1 |
| One line printed at a time | median 20.7–20.8 µs, p95 24.9–25.6 µs per take; 1 row copied, 59 moved |
| The same terminal idle for a second | 0 publications, 0 takes, Content had work at 0 of ~1,000 checks |
| A Markdown document of 2,000 blocks (132 KB) as a measured list (`load markdown_document`) | cut in 2.3–5.0 ms (a worker's part); shown in 0.9–1.6 ms of Content time; read upward, 300 steps of 240 px: median 0.3–0.5 µs, p95 299–491 µs per step, 74 rows exist; an edit off screen: 71–118 µs, no row made again |
| 1,000 cards showing a Markdown description (6 blocks each; `load markdown_cards`) | median 42.6–65.7 µs, p95 76.7–87.5 µs of Content time per card built; 22.9 KB per card |

Round 3's notes:

- **Images** are in (C-62); their bytes come from `World::image_from_bytes`, or from
  `World::image_source` (`Request::Fetch`, which the Backend's adapter answers).
  Pictures get sharper on zoom now that the Stage sends `Demand` on a scale change within a
  level (994c321c, with render's one-line change).
- **The code view** (C-67) and **the editor** (C-70) are in. Not yet: horizontal scrolling of a
  long line (the view lays out only the columns `code_columns` names; the editor does not move
  them with the caret yet), drag to select, find and replace, saving (the editor holds the text;
  writing a file waits for a Backend request), language servers.
- **Markdown blocks**: a parser into blocks with stable ids is drafted outside the tree (not
  landed); colour spans (C-66) are in, so it can.

## How to build, test and measure

Always through the shared guard, inside the dev shell (07-workstreams §3–4):

```sh
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-content CARGO_BUILD_JOBS=2 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh content test -p lince-content -p lince-components
# lint (dependencies' working trees may not lint clean):
... cargo-guarded.sh content clippy -p lince-content -p lince-components --all-targets --no-deps
# the demo and the card/keystroke figures:
... cargo-guarded.sh content run -p lince-content --example headless --profile fast -- --measure
# the relation view and typed-edit figures:
... cargo-guarded.sh content run -p lince-components --example measure --profile fast
# the relation view's timeline on the real Stage with the real Dynamics thread:
... cargo-guarded.sh content test -p lince-components --test null_stage relation_view_timeline -- --ignored --nocapture
# the terminal: flood, idle, one-line scroll (the double), and key to echo on the real Stage:
... cargo-guarded.sh content run -p lince-components --example load --profile fast -- terminal
... cargo-guarded.sh content test -p lince-components --test null_stage --profile fast --no-run
#   then, inside the dev shell (the Stage links libxkbcommon), under the lock:
#   LINCE_HZ=60 <that binary> --ignored --nocapture --test-threads=1 terminal_echo_latency
```

`load [name…]` runs only the scenarios whose names contain one of the words (round 4 added
`markdown_document` and `markdown_cards`).

```sh
# the terminal's take and encoding on the Content thread, a feeder thread playing the emulator
# (no components crate, so it builds while a dev-dependency of components does not):
... cargo-guarded.sh content run -p lince-content --profile fast --example terminal [flood|line|idle]
```

Measuring: take `target/.measuring.lock` with `workstream=content <ISO time> <what>`, wait with
`tools/wait-quiet.sh content`, run three times, report median and spread with the conditions.

The real-Stage tests build `lince-stage` (a dev-dependency); when the Stage's working tree does
not compile, every test target here waits for it.

## Public API and neighbours

Tools use `lince_content::world::World` and `lince_content::vocab` only (PORTING.md lists the
calls). For the Program: `World::on_turn_end(Rc<dyn Fn(&mut World)>)` runs once at the end of a
turn in which tool code ran, before layout and publication, never at rest;
`World::remove(items)` frees the rows (an owner's cards' too) and sends `ShellRequest::Remove`;
`World::stage_command(command)`; `ShellEvent::Selection` (C-78). Tools:
`World::image_source(parent, l, v, source, max_bytes, fit)` shows a picture fetched once per source
(C-79). Content depends on `lince-wire` (the contract with the Stage and Dynamics), Parley,
swash and AccessKit. Dev-dependencies: `lince-stage` (the null host), `lince-dynamics` (the
real Dynamics thread in tests). Consumers: `crates/next` (the Program: `Tools`, the bus,
`Content::run`), `crates/tools-boards`, `crates/controls` and the other tool crates.

Round 4 additions: `World::terminal_on_size`, `term_follow`, `term_scroll_lines` (terminals);
`World::poster()` → `jobs::Poster` (work posted from other threads, run in the next turn);
`World::set_ext` / `ext::<T>()`; `World::item_size(item)` (tracked); `World::mono_face`;
`World::markdown`, `markdown_list`, `md_block`, `rich_label`, `mono_label` (`content::markdown`);
`World::code_reveal_col`, `code_first_col`; `World::save_file`, `on_saved`, `bus::file_stamp`,
`Request::SaveFile`, `Receipt::Saved`, `SaveOutcome`; the double's `areas_of`. Tests: content 46
unit, 17 terminal, 2 Markdown, 25 protocol and the rest; components 16 unit and 47 in its test
files (2 ignored).

## Open questions and known issues

- A 1,000-card relation view does not come to rest within 40 s on the null Stage in a debug
  build: there `lince-dynamics`, rapier and parry run at opt-level 0, so the physics thread
  cannot keep 120 Hz and cooling stretches in wall time, and Dynamics found an island of about
  935 touching cards that never sleeps (being fixed there). Time that test with the Program's
  overrides (`--config profile.dev.package.lince-dynamics.opt-level=3`, the same for rapier3d
  and parry3d) or the fast profile, and say so with the figures.
- The Program still adds Protein Areas with `add_item`; the one-line move to `Tools::declare`
  makes an Area seen only as a summary place its cards.
- `UiEvent::Demand` carries no distance: "nearest the view's centre first" relies on the
  Stage's order of demand events (asked of Stage · shell).
- A released item publishes an empty hit map; below Live the Stage hits an item over its whole
  box when its map is empty (DS-28 as amended in b38a37d8), so released cards can be picked up.
- The terminal: a full-screen take (190 µs in the double) is still above `05b` §8's ~120 µs;
  what is left is the encoding itself, about 2.7 µs per row of 213 cells (the glyph prims, the
  row's glyph list, the arena write; the double's arena writes word by word). Key to echo on
  screen averages about 0.7 of a period at 60 Hz (keys at random phases) and one period for a
  key just after a vblank: the Stage's latch lead is part of it (DS-34). Combining marks are
  dropped by the emulator (a cluster cell, shaped once and cached, is not built); the grid does
  not follow the item's size yet (`Session::resize` exists; nothing calls it on `Configure`); no
  scrollback (`05k`: the Stage owns scrolling back).

## Next steps, in order (after round 4, 2026-11-26; the owner's priority: interface speed first)

1. **The terminal's encoding** (146–148 µs of a 176–179 µs flood take, loaded machine, against
   `05b` §8's ~120 µs). Profile `examples/terminal flood` first (`perf record` through
   `run-guarded.sh`; perf is in the nix store, `perf-linux-7.3.4`). Suspects, in order: the
   per-row chunk overhead in `encode::publish_item` (owner clones, `inherited_clip`, the glyph-use
   boxes of `glyph_uses_unique`), the stage double's word-by-word arena write (the GPU Stage
   copies with one `memcpy`: measure the encoding without it), the per-glyph table lookup and
   `first_use`. C-85 (size classes) and C-76's row skipping are already in.
2. **The Organ library's packages** (CC13): the Backend's shapes are agreed (main, 26 November):
   the catalogue `{"source":"sand-packages","organ":<uid|null>,"offset":0}` (rows: name, kind,
   author, execution, public, origin_verified, origin, version; field ids 29, 4, 46–50, 32), one
   package `{"source":"sand-package","package":<row id>}` (adds permissions 53, licenses 51,
   credits 52, payload 54), receiving `{"action":"sand-package","operation":"receive","package":
   <row id>}`; show the permissions before receiving. Saving into the Organ (`create-record` of
   kind Sand) is mapped by the Backend.
3. **Markdown**: strong and emphasis are colours today (C-88); faces in spans (a bold and an
   italic face per family, on the word path and Parley's) would show them as type.
4. Builds nearest the view's centre: C-60 builds the newest demands in the Stage's order (DS-22:
   nearest first); a test with the real Stage that a burst builds centre-first would pin it.
5. The summary chunk's look; inline text boxes in the accessibility tree (`SetTextSelection`);
   the text tools; compositions on the template path (about 1.2× a built-in today).
6. Queued by main on 26 November, not started: the drag-out side (`ShellRequest::DragOut`,
   `UiEvent::DragOutEnded`; shell 41ce4c8f), and components opening the file picker
   (`ShellRequest::FilePicker`, `UiEvent::FileGranted` / `FileRefused`; shell b0178abc) — a
   granted file's source then goes to `DocStore::open_file` (C-92).

## Components

- `src/composition.rs`: user compositions (`PARITY-compositions.md`: CC1–CC10, CC14–CC18 built;
  CC11–CC13 later). `Kind::Composition(CompositionDef { body })`. A Record part resolves its
  Record UID through a `uid_eq` query of its own with a field mask and shows the Record card
  (`card::record_card_body`), the body (`card::description`) or a call placeholder (C-80).
- `src/terminal.rs`: the VT/xterm emulator (`Vt`), sessions (`SessionStore::open`, the on-open
  hook `set_on_open(Box<dyn Fn(&str, &TerminalDef, Arc<SessionIo>)>)` where the Program hands a
  new session to the Backend's adapter), `Session::io()` → `SessionIo` (`write_output` bounded at
  256 KiB in flight, `wait_input` → `SessionEvent::{Input, Resize, Close, Timeout}`, `exited`,
  `close`), `Kind::Terminal`. The emulator parses into its own `Grid`, holding no lock, and
  publishes into the session's `TermShared` after a 16 KiB piece once Content took the last
  publication, and before it waits; `Session::resize` reaches it through the output queue.
- Composition parts of other crates' kinds: `tools.compositions.parts.register(kind, builder)`.
- `src/editor.rs`: the code editor, `Kind::Editor`; the columns follow the caret (C-87), find
  (Ctrl+F, F3, C-90), a document opened from a granted file (`DocStore::open_file`) saved with
  Ctrl+S, guarded by the hash of what was read (C-92).
- `src/castles.rs`: custom Castles' model (`Castles`: list, status, selection, outbox; the Program
  answers with `post_list` / `post_done`) and library, `Kind::Castles` (C-89).
- `src/organ.rs`: the Organ library of Sand components, `Kind::Organ(OrganDef { sub })`; its
  outbox `OrganOp::Add` is the Program's to place (C-91).
- `src/card.rs`: descriptions as Markdown blocks (`description`, the first 4 KiB, at most 24
  blocks); `body_document` for a long body (C-88).

- `Tools::install(w)`, `Tools::builder(kind)`, `Tools::declare(w, item, title, kind)` (binds a
  Protein Area's or Kanban's data at declaration), `Tools::settings(w, item)` (what to save),
  `Tools::close(w, item)`.
- State: the Todo's parity lines (`05ah`) except the ones marked "changed"; the Kanban with its
  columns' rules, a drop through Dynamics, settings and Resume; the Protein Area with Grid,
  Groups, Graph (through Dynamics), match-only filters and arrows; the Record card with its
  accordion kept per Record.
- Tests: `tests/tools.rs` (the double), `tests/null_stage.rs` (the real Stage; the relation
  view also with the real Dynamics thread), `tests/dynamics.rs` (the Kanban with the real
  Dynamics thread).
- Next: the tools follow the priority above (readable-only builds, measured costs).
