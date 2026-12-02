# lince-interface — hand-off

Lince's interface. `lince` starts it in every mode (in a window, `--park`, `--park-nested`)
through this crate's library (`lince_interface::product`); the `lince-interface` binary is its
development program, on a development data directory of its own
(`$XDG_DATA_HOME/lince-interface/dev`, or `--data DIR`, or `LINCE_INTERFACE_DATA`). It opens the
saved scene, starts the Stage, Content, Dynamics and the backend in one process, connects them,
and runs the workloads that measure them. The mobile app's presentation is a separate crate,
`crates/mobile-presentation`. Design: `.agents/reports/interface-architecture/04-tuned-architecture.md`
(`05n` threads and queues, `05h` start-up, `05o` the workloads). Every choice that fills a gap
in the design is in [`DECISIONS.md`](DECISIONS.md) (J-* for the journal and scene, P-* for the
program); this file does not repeat them.

Owned paths: `crates/interface` (`src/adapter/**` is the Backend workstream's; its section is
below), `crates/journal`, `crates/scene`.

> **Paths in the dated sections and in the PARITY and DECISIONS files.** Until 28 November this
> crate lived at `crates/next` (package `lince-next`), and `crates/interface` (`lince-interface`)
> was the crate that held the previous interface's native modules and the mobile app's
> presentation. Its native modules were removed (commit `d3edac64`) and the rest moved to
> `crates/mobile-presentation`. A path `crates/interface/src/native/…` in a record names one of
> those removed modules (`git show d3edac64^:crates/interface/src/native/…`), not this crate.

> **Never the owner's data.** `lince-practice` loads the handbook through `lince-resources`, which
> kept its library under `~/.config/lince` whatever `LINCE_CONTENT` said (it wrote the handbook's
> text into its catalogue there). Since round 8 lince-interface sets `LINCE_CONTENT` in its start-up
> re-exec (the repository's `institute/trails` unless a usable local path outside the owner's
> directory is named) and the library's root to `<data>/content-library`
> (`lesson::set_up_source`, P-51), and `lesson::Handbook::load` refuses to run before that. Tests
> never load the handbook: they give the engine a handbook of their own. The same holds for any
> crate that resolves Lince's default directories (P-01: the data directory).
>
> This is the rule of the **`lince-interface` binary and of every test and driven case**. The
> product (`lince`) runs the same interface on Lince's own data directory, on purpose; nothing in
> the workstreams ever starts the product.

## The switch (28 November): `lince` starts this interface

**State: written and compile-checked; nothing of it was run** — not the product, not
`lince-interface`, no test. `crates/lince` no longer depends on `lince-sandbox`, `lince-park` or
the old `lince-interface` crate; nothing was deleted then (the old crates were removed afterwards: "Removal of
the previous interface", below).

Compile-checked in the `.#interface` shell, warnings denied: `-p lince` (default features;
`--no-default-features`; `--features park`; `--no-default-features --features
park,instinct,facade`), `-p lince-interface --lib --bins --tests`, `-p lince-facade --lib --examples`,
`-p xtask --bins --tests`. No system library was missing. Commits: `782f2857` (claims),
`bdfe5507` (the library face), `19369961` (the product), `0675ca36` (xtask), `c1abd393`
(packaging).

### What `lince` starts

| `lince …` | Before | Now |
| --- | --- | --- |
| (no mode), `--no-tray` | `lince_sandbox::run_native_interface` | `lince_interface::product::run`, `Mode::Window { tray }`: `window::run_on` on the nested host, no script, until the window ends; the tray icon and close-to-tray of `tray.rs` |
| `--park-nested` (`--park-outputs N`, `--park-duration N`, `-- PROGRAM ARGS`) | `lince_park::nested::run` | `Mode::ParkNested`: `window --session --host nested` (the Compositor, Xwayland, the session's commands), 1,280 × 720, N windows, ended by itself after N seconds when asked |
| `--park` | `lince_park::session::run`, after `session::reexec_environment` | `Mode::ParkSession`: `window --session` on the displays (`--host drm`), until "Log out of Park". No environment re-exec: each program the session starts gets its environment from `launch.rs` |
| `-- PROGRAM ARGS` (Park) | `lince_park::launch::Application` | `WindowOptions::applications`: `launch::direct`, literal arguments, no shell |
| `--showoff` | the old Showoff resource | `Opens::showoff`: `driver::showoff::open` posted to Content once the adapter runs |
| `--laboratory-fiote` | the old guided test in the window | `Opens::laboratory`: the Laboratory's panel opens; its "Test real Fiote conversation" is the test. The `--laboratory-record/-profile/-model/-reasoning/-separate` options are not carried into the panel |
| `--laboratory-fiote --laboratory-headless` | the old interface headless (`laboratory::fiote::run_headless`) | backend only, in `crates/lince/src/fiote_laboratory.rs`: `laboratory_prepare`, the greeting as a message, `laboratory_verify`; the options are honoured. Works in a headless build too |
| `--laboratory-headless` (`--laboratory-output FILE`) | `laboratory::run_headless(StressConfig)` | the driver: `drive --suite all [--report FILE]`. `--laboratory-max-sands` is not read |
| `drive …` (new) | — | `lince_interface::product::drive` → `development(["drive", …])`: the driver starts the calling program again per case, so the product routes `drive` first thing in `main` |
| `--park-performance-check` | `lince_park::responsiveness::run` | the driver's stress cases on the headless host (`drive --suite stress --host headless`): the nearest counterpart, **not** the same measurements |
| `--park-power on\|off` | `lince_park::power_client::run` | **not replaced**: the new Compositor has no display-power protocol (no `wlr-output-power-management`). The flag answers with that sentence |
| `--language TAG` | the old crate's `i18n` (`lince_interface::i18n` then) | `lince_i18n::Language::from_tag` |
| `--server`, admin commands, `lingua`, `--simulation`, `--mcp-stdio` | — | unchanged; their instance claims are `utils::instance::claim_headless` |

The `ui` and `park` features both mean "with `lince-interface`" now (a Linux-only dependency): `ui` is
the window, `park` the two Park modes. On another system `ui` builds a headless program (the
old window was portable; this interface is not). `instinct` is `cell/instinct` only (the Instinct
components are always in the interface); `stuff` was kept as an empty feature then and is removed now.

### The data directory and the Cell

- **The data directory is the product's**, resolved by `crates/lince` exactly as before
  (`utils::config::lince_data_dir()`, `--directory`). `product::run` builds `Config::product(dir)`:
  `data_dir` is that directory, `cell_dir()` is the directory itself (not `cell/`), the scene
  journal is `<data>/scene/`, and the interface's other files lie beside the Cell's:
  `interface.lingua`, `park.json`, `custom-castles/`, `assets/`, `file-grants.kept`,
  `picker-folders.json`, `thread-drafts.json`, `ide-drafts/`. The Stage's pipeline cache goes to
  `utils::config::lince_cache_dir()/stage`. The handbook is the product's own
  (`lesson::use_product_source`: `LINCE_CONTENT` or Lince's default, the library's catalogue where
  Lince keeps it).
- **The Cell is opened once, by `crates/lince`**, as before (`cell::Cell::open` with the
  product's options, then the admin bootstrap, the facade, `start_information`). The interface
  is lent it: `Backend::lent(runtime handle, cell.runtime().clone())`, which is what the old path
  did with `CellHandle`. `window::run_on` takes the lent backend in place of opening one;
  `Backend::shutdown` stops nothing for a lent Cell; `crates/lince` stops its Cell after
  `product::run` returns. **Cost:** the product's window shows only once the Cell is open, not
  while it opens as `lince-interface`'s does (`05h` §5; P-94 says how to get that back).
- **The refusal of the owner's directory** (`config::check_separate`, the `LINCE_DISCOVERY_INTERNET`
  re-exec, the development data directory) is in `development()` only: the `lince-interface` binary
  and `drive`. It is not on the product's path.
- **What is left to do after the run** comes back instead of being done inside the window
  (`window::After`): the owner backup (`Ended::backup`, captured by `crates/lince` with the Cell
  stopped, as before) and a restart. `lince` restarts through `product::restart`, which keeps the
  Stage's driver settings out of the new process's environment.
- **Before any thread**, `crates/lince` calls `product::start_of_process` in a run that shows
  the interface (the Stage's driver settings, P-66's capability, P-67's base nice value), and
  `product::backend_priority`: when the frontend cannot be raised, the product's runtime threads
  take the lowered nice value as they start and the Cell opens on a lowered thread (P-28).
- **Claims: one mechanism, `utils::instance`** (`claim`, `claim_session`, `claim_headless`), moved
  out of `tray.rs`. `crates/lince` claims before it opens its Cell and hands the claim to the
  window, which attaches its listener to the Stage (`tray::attach`). The facade's example and
  `admin/ailuros.rs` use `claim_headless`. `lince-interface` alone still claims inside `window::run_on`.

### What the window had to learn

`window::run` opened on the fixture's relation view and failed without one ("run `lince-interface
fixtures` first"), which a user's data directory never has. Now (`window::run_on`):

- the relation view is needed only by the workloads (a script, a record, `--backend-load`);
  any other run shows the saved scene as it is. `rel` and `def` are options there;
- **an empty saved scene (a first start) gets one workspace, "Workspace 1"**, saved first, then
  its default elements like any other. Since the import (below, "Import of the previous
  interface's workspaces") the product first imports the old interface's saved workspaces when
  the directory has them; "Workspace 1" is made when it has none or they do not read;
- the workspace this function places itself is the relation Area's, else the first not in the
  trash and not spatial. **Known limit:** that workspace is placed flat; if every kept workspace
  is spatial, the first one's World is not installed (the others go through `spaces::loads`);
- the product's run waits for nothing of the workloads (`until_end`) and starts at the saved
  zoom.

### xtask

- `test-interface [all|protein|edit|input|TAG]` and `check` now run the driver
  (`cargo run -p lince-interface -- drive --suite …`) instead of the old Laboratory's rules.
- `park session` is unchanged (`lince --park`); `park nested` runs `lince --park-nested`;
  `park ci` checks `lince` (three feature sets) and `lince-interface`, and tests `utils::instance`;
  `park release` is unchanged.
- **Removed from `park`** (they only served the old Park; no counterpart was wired):
  `validate`, `control`, `showoff`, `showoff-ready`, `screenshot`, `clipboard-check`,
  `protocol-check`, `input-check`, `graphics-check`, `graphics-gate`, `native-check`,
  `policy-check`, `native-client-check`, `worker-check`, `sync-check`. Their sources
  (`crates/xtask/src/park/validation.rs`, `park/validation/**`, `park/showoff.rs`) were removed
  with the previous interface.
- Left as they were, still naming the old crates as cargo packages: `check-instinct`
  (the old `lince-interface` crate's tests; now `lince-mobile-presentation`'s), `design native`
  and `workspace` (`lince-sandbox` examples; removed with the previous interface).
  `ui-test` and `android-smoke` drive the mobile app and keep `lince-host`'s `testing`.

### Packaging (edited; **no nix build was made, nothing was evaluated beyond the dev shell**)

- `flake.nix`, `mkLince`: `RUSTC_WORKSPACE_WRAPPER` (the `-Zhigher-ranked-assumptions` wrapper,
  as CI does); the CJK face installed to
  `share/lince/fonts/NotoSansMonoCJK/` with its licence; `xwayland` on the wrapper's `PATH`
  (`parkRuntimeTools`); `passthru.lincePark.clearsInheritedCapabilities = true` for the Park
  build from source. The Park session package was already the product (`lince-park = lince-ui`,
  whose `lince-park-session` runs `lince --park`).
- `mkBinaryPackage` copies `share/lince/fonts` when the release has it; `.github/workflows/build.yml`
  puts the font into the release archive.
- **Still needed:**
  - (done with the import, **edited, never run in CI**) `.github/workflows/build.yml` no longer
    builds `--example park-responsiveness`: the "Build Park measurement probe" step, the
    upload of its archive, the `park-measurement` job that verified and packaged it, the
    `park-probe` matrix entry and the three `needs: … park-measurement` were **removed**, not
    pointed at `lince drive --suite stress --host headless` (that is a run of the application,
    not a second binary to build and package). Left: the `tooling` job still checks the
    `matching_park_probe` filter of `institute/packaging/linux/build-info.jq` against a
    fixture; both are now without a user;
  - the binary package does not declare `clearsInheritedCapabilities` (it may be an older
    release): declare it once a release from after the switch is pinned;
  - (done with the removal of the previous interface) `xwayland-satellite` and the licences of
    `bevy-ui` and `smithay-capture` are no longer installed. The packaging checks (`park-checks.nix`,
    `launch-checks.nix`) exercise the launcher and the module with fixtures and were left as
    they are; `park-module.nix`'s comments still speak of the Park this replaced
    (`park-validation.md`, which described the removed `cargo xtask park validate`, is removed;
    `park.md`'s controls and capabilities sections are marked as not yet checked against the
    new compositor);
  - the development program's own Park package (`lince-next-park`, `park-next.nix`) was removed
    when the crate was renamed: `lince-park` (`lince --park`) is the one Park package;
  - on macOS the `lince-ui` package builds a headless program.

### Not replaced, and why

- `--park-power` (above): no display-power protocol in `crates/compositor`.
- `lince_park::session::reexec_environment`: no process-wide session environment. Programs the
  session starts get `WAYLAND_DISPLAY`, `DISPLAY` and the toolkit variables from `launch.rs`,
  and since the import's round `XDG_SESSION_TYPE=wayland`, `XDG_CURRENT_DESKTOP=Lince` and
  `XDG_SESSION_DESKTOP=Lince` too (`launch::as_client`, the old `lince_park::launch` values;
  set for every program Lince starts, in a session or in a window, as the old launcher did).
  Since the import's second round `launch::as_client` also removes `XAUTHORITY`,
  `XDG_ACTIVATION_TOKEN`, `NIRI_SOCKET` and `SWAYSOCK` (`launch::INHERITED_ONLY`) for every
  program it starts, in a session or in a window, as the old launcher did in both its modes:
  `DISPLAY` is Lince's Xwayland or none (no authority file is made for it), the token was the
  one Lince was started with, and the sockets are another compositor's; one unit test, not
  run. `LINCE_PARK_UWSM` is removed too (since the uwsm readiness, below). The old launcher's
  other removals (`I3SOCK`, `HYPRLAND_INSTANCE_SIGNATURE`, `WAYFIRE_SOCKET`, `WAYLAND_SOCKET`)
  were not asked for and are not done. A terminal session's program
  (`adapter::terminal`, which builds no `Command`) and commands the engine runs inherit the
  process's environment.
- The old Park's uwsm readiness **is** replaced (code only, never run): in a `--session` run
  with `LINCE_PARK_UWSM` set to an absolute path and `NOTIFY_SOCKET` present (the park module's
  `withUWSM`), `window::run_on` calls `launch::tell_uwsm_ready` once the first frame shows the
  scene: `$LINCE_PARK_UWSM finalize XDG_CURRENT_DESKTOP` on a thread of its own, as a client of
  the socket (`WAYLAND_DISPLAY`, `DISPLAY` when Xwayland runs, `XDG_CURRENT_DESKTOP=Lince`),
  five seconds to finish, a line on standard error if it fails. One unit test of the command,
  not run.
- The old window's size (800 × 640) and its `interface-assets` directory: the window opens at
  1,600 × 900 and uses `assets/`.
- A lowered backend on a thread the Cell starts later from a frontend thread: none known, not
  checked.

### Removal of the previous interface (28 November; code only, never run)

**State: committed and compile-checked; nothing was run.** One commit per part, each revertible
on its own (the move first: reverting a deletion without it leaves the old code reading files
that moved).

- **Moved out first:** the Freedoom engine, host and game data to `crates/interface/freedoom/`
  (`build.rs`, `spaces/components/freedoom*` read them there); the Fiote fixtures to
  `crates/cell/tests/fixtures/fiote/`; `showoff-parts.json` to `crates/store/tests/fixtures/`.
- **Removed:** `crates/sandbox`; `crates/park` and `crates/park-clients` (the two probes served
  the old Park's validation only and were not moved); `crates/vendor/smithay-capture`; the
  native half of the old `crates/interface` (`src/native/`, its features, modules, examples, fixtures,
  licences, build steps and dependencies); xtask's `design native`, `workspace showcase` /
  `baseline`, the old Park validation runner and Showoff; `institute/packaging/linux/park-validation.md`
  and `park-fixtures.json` (the removed runner's procedure and fixture).
- **Stays:** the old `crates/interface` (now `crates/mobile-presentation`,
  `lince-mobile-presentation`) with the features `crates/mobile` uses (`ui`,
  `models`, `images`, `map-presentation`); `crates/host` (`lince-host`: through it, and xtask's
  Android `ui-test` / `android-smoke` driver); `crates/presentation-models`; the vendored Bevy
  crates (mobile's Bevy uses them), `laya` (`crates/fiote`) and `flexaudio-mic` (`crates/media`).
- **The old Demeter Castle** (the old crate's `src/native/demeter_castle*`, the last old files)
  is deleted too, with `src/native/`: its uncommitted work lives in the new Demeter and the
  engine (see "Demeter" below).
- `lince-host` keeps the features only the old interface turned on (`backend`,
  `layout-telemetry`, `behavior-checks`, `test-driver-async`, `wake-timer` outside `ui`).

## Demeter (28 November; code and `cargo check` only, nothing run)

The meal planner: `src/demeter.rs` (state, operations, replies), `src/demeter/` — `controller.rs`
and `controller/replies.rs` (pure: an operation or a Cell reply changes the editor and returns
effects), `editor.rs` (drafts → exact plan edits), `pages.rs` + `pages/` (the eleven pages as
`lince_spaces::demeter::Control`s), `placement.rs` (fields, Cell requests and their
sessions, polling, saving), `transport.rs` (the local Cell runner), `navigation.rs` (Records,
the shopping Protein, the Karma rule, the sources), `persistence.rs` (`demeter.castle`), `tests.rs`.
The panel itself is `crates/spaces/src/demeter.rs`.

- **The uncommitted Demeter work** (an earlier session's, released by the owner) is all in:
  the engine half is commit `3e4a1829` (live shopping Needs, Shopping / CompleteShopping /
  ShoppingReminder / ShoppingDue, a profile on a Record, meal shares, FoodComposition, accept and
  project from the saved result); its old-interface half (the eleven-page sidebar, Profile Record,
  Food composition, Meal portions and Shopping pages, the food picker, the Karma reminder, the
  live shopping Protein) had already been carried into this port, which was written from it. The
  old files are deleted.
- **Tests** (`src/demeter/tests.rs`, compiled, never run): the old Castle's (food bounds through
  the controls, per-food drafts and the saved editor, late save replies, every page and the
  collapsing sidebar, failed requests keeping values) and the new work's (live shopping, the
  reminder's time, the list per plan and "Bought", the linked profile and late replies, meal
  shares, the import of an old saved editor). The old end-to-end test through a Cell (save
  prices, solve, preview, accept) is not ported: `crates/engine/tests/demeter.rs` covers the
  same commands, and a protocol test needs a Stage with a local Cell.
- **The import** carries an old Demeter Castle's editor (`castle`) as `demeter.castle`.

## Import of the previous interface's workspaces (28 November; code only, never run)

**State: written and compile-checked (`-p lince-interface --lib --bins --tests`, `-p lince`); nothing
was run — not the product, not one of its 24 unit tests.** (Round 2, the same day: Protein
Areas, the Record Castles made of an Area, a drawn Area's filter, Record changes and creation
defaults, the Castles' settings the new components save the same way, and the tiling arrangement.) The format was read from the old
code only; no real `interface.json` was opened. Code: `src/import_old.rs` (the module's doc
comment has the old document's shape), called from `window::run_on`.

**When.** The product's run only (`Lent`), on a scene with no workspace and without the global
setting `import.previous-interface`, in a data directory that holds the old interface's state.
The old writer saved snapshots, `interface.snapshots/<20 digits>.json`, and its loader read
`interface.json` only when there was no snapshot: the import does the same (the 8 newest
snapshots are tried, newest first; with snapshots present `interface.json` is not used). The
old files are opened for reading only. The operations go to the journal as the first batch,
before the purge of the trash (the order of those two batches was swapped: the purge may now
take an imported workspace) and before the default elements, which every imported workspace
gets like any other. `import.previous-interface` (owner `Pid::NIL`) then holds a sentence
("imported N workspaces and M items; K not carried over", or "nothing: why"), so the import
never runs twice. The notice is one line through `World::notices`; the full list is
`previous-interface-import.txt` in the data directory, beside `scene/`.

**A document that does not read imports nothing**: not JSON, not an object, a `version` or
`format` key (no old version wrote one), `workspaces`, `sands` or `records` missing, no
workspace that reads, larger than 64 MiB. The scene stays empty, the mark and the notice say
why, and "Workspace 1" is made as before.

**Mapped.**

| Old | New |
| --- | --- |
| workspace: name, order in the file, `center`, `zoom` | `Workspace` name, `order`, the flat camera |
| `deleted_workspaces` (Unix s) | `workspace.trashed` (ms); the retention then applies at once |
| an item's `position` (centre), `size` | `pos`, `natural` |
| `placement.order` | the stacking order, bottom to top (equal orders: Areas first, then file order) |
| `placement.pinned` (the fraction of the screen its centre sat at, its scale) | `Pin`: the same anchor kept inside the screen, the offset that puts the box's centre there, the scale |
| `placement.group` | one `Group` per old group |
| `placement.spatial.world_pinned`, `follow_slope` | the `WORLD_PINNED`, `FOLLOW_SLOPE` flags |
| `desktop.minimized`, `.maximized`, an item's `floating` and `free` box | the `MINIMISED`, `MAXIMISED`, `FLOATING` flags; in a tiled workspace, or maximised, the item comes back at its free box |
| `desktop.mode` `row`, `column`, `grid`, `scrolling-columns`, its `gap` (0–256), and for scrolling columns its `columns` (`items` by layout identity, `width` third / half / two-thirds / full / `fraction` / `pixels`) | the workspace's `Arrangement` (`Row`, `Column`, `Grid`, `Columns`; one tile per item, by weight; the workspace's camera as the one to restore), set by one `SetWorkspace` after its items, naming only the items the scene took; the members it does not list take new columns when the Stage loads it (`Stage::set_arrangement`) |
| Sand `Square` (`Kamalie`), `Text`, `EditableText` | `sands.square`, `sands.text`, `sands.editable`, with `texts` as `sand.areas` |
| Sand `Todo` | `todo`, with `todo.protein`, `todo.show-ids`, `todo.new-task` |
| Sand `Operation`, `WorkTimer`, `AccessControl`, `Visibility`, `Trust`, `HandCamera`, `Video`, `Sync`, `Freedoom`, `Terminal`, `Configuration`, `Organ`, `Ontology` | `files.operation`, `life.time-castle`, `sync.access`, `spaces.visibility`, `trust.castle`, `media.hand-camera`, `media.video`, `sync.castle`, `spaces.freedoom`, `terminal`, `spaces.configuration`, `sync.organs`, `boards.ontology` |
| `proteins` | `records.protein-castle`, with the draft's name, slug and query (the backend's JSON, as text) |
| `karma_castles`, `simulations`, `frequency_castles`, `transfer_castles`, `recorders`, `documents`, `demeters`, `drawings`, `extension_sands`, `editors`, `explorers`, `calendars`, `maps`, `kanbans`, `instincts`, `assertions`, `shaders` | `life.karma`, `spaces.simulation`, `life.frequency`, `sync.transfers`, `media.recorder`, `files.document`, `spaces.demeter`, `spaces.drawing`, `records.extensions`, `ide.castle`, `files.explorer`, `boards.calendar`, `spaces.map`, `kanban`, `instinct.reader`, `boards.assertions`, `spaces.shader` |
| what those Castles saved, where the new component saves the same thing | Karma Castle `search` → `karma.filter`; Frequency Castle `search` → `frequency.filter`; calendar `year`, `month` → `calendar.year`, `.month`, `start`, `end` (`YYYY-MM-DD`) → days since 1970 in `calendar.start`, `.end`, `selecting_end` → `calendar.setting-end`, `timezone` → `calendar.zone`; Kanban: the Protein of its `board.source` Area (local, Records, at most 1,024 bytes) → `kanban.query`; Instinct `page` → `instinct.page`; Assertion Castle `selection` (`predicate`, `name`) → `assertions.chosen`; Drawing `drawing` (both save `nucleus::drawing::Drawing`; up to 4 MiB) → `drawing.strokes`; File Explorer `grid`, `ignored` → `explorer.grid`, `.ignored`; IDE `explorer.ignored`, `settings.autosave_seconds` (2 or 5), `language_tools` (the same shape) → `ide.ignored`, `ide.autosave`, `ide.tools`; Document Viewer `zoom` → `document.zoom`; Extension Editor `settings.record` (local) → `record.uid`; Demeter `castle` (the same editor state: plan, page, drafts; read and validated by `demeter::import_state`, up to 8 MiB) → `demeter.castle` |
| `media`: `Link` | `sands.link` with `link.url`; `Image`, `ImageSource`: `sands.image` without its source |
| `areas` (not a Kanban's column) | a drawn Area (`areas::settings_of`, `areas::record_of`): name, shape (square, circle, polygon), reach, depth, on/off (off when paused), force (direction, law, strength), target, sorting, scale, immunity, background (colour and opacity), hole, the right edge |
| an Area's `filter` (a Protein filter, local, running) | the Area's filter (`area.filter`): the query compiled as the old Castle did, without its limit, fields, includes and aggregate (every match) |
| an Area's `rules` + `match_all` (no Protein filter) | the Area's filter: a Protein (`all`/`any` of `slug_eq`, `kind_eq`, `quantity_eq`, `uid_eq`) when every rule is one of these; with a rule on the title, the adapter's own matcher of the rules (`adapter::kanban::spec` over every Record) |
| an Area's `change_filter` | the same filter, when it is the Area's filter, or when the Area has no other filter and does nothing else (the new Area has one filter for what it moves and what it changes) |
| an Area's `changes_enabled`, `changes.enter` / `.leave` (`quantity`, `assert`, `retract`, `assign`, `unassign`) | `area.changes.off`, the entry and exit crossings (same quantity syntax, same limits; refused whole when the new rules refuse them) |
| an Area's `creation` (`file_origin`, `assertions`) | the creation defaults: the origin, each Assertion as the draft assertion editor's entry (`concept` = predicate; the object a `target` when it is a plain slug or identity, else an `address`; `amount`, `unit`); not "everywhere" |
| an Area's `protein` (local, a query of Records) | **the drawn Area made a Protein Area in place** (`records::declare_drawn_protein`): `area.protein` (the draft compiled as the old Castle did, its fields dropped — the cards ask for theirs —, written without its defaults; a relation view asks for its links, `kinds: ["*"]`, both ways, depth 1), `area.presentation` (`lince_components::protein::to_json`'s form: `view` relation when `relations` and an enabled graph layout, else cards; `arrows` = `relations`; `listen` = `listen_record_selection`; `columns`, `gap`, `width` clamped to the new ranges; `group` from `grouping.horizontal/vertical.property` when the new cards have that field; `record` = `record_cards` without a presentation; `nearest` = `closest_end_date`; `effects` = `shader_effects`; `enabled`; `delete` = `delete_button`; `properties` from the presentation's `fields` — else the `bindings` — each with its binding's `square`, `editable`, width, height, overflow and the presentation's `fills` as its `local`) |
| the Protein's `relation_styles` (a relation view) | `area.relation-rules` in `lince_records::relation::to_json`'s form (tokens by their place in `relation::TOKENS`, the same 19 in the same order), refused whole when `relation::from_json` refuses them; none saved is `[]` |
| a binding `schema:<schema>:<field>` (an extension column) | `area.extension-columns` (`columns::to_json`'s form) |
| an Area whose Protein asked for one Record by identity (limit 1) shown as its Record card | that Record's component, titled with the Area's name: `window_record` → `records.window-record` (`record.uid`, or `window.identity` while it was being created; `window.title`, `window.app-id`); `command` → `files.command` (`record.uid`, `command.cwd`, `command.show-output` when off); otherwise `records.record-view` (`record.uid`, `record.fiote` for a Fiote Castle, `record.delete`) |

Every native item starts from its kind's starting settings (`store::starting_settings`) with the
carried ones over them, and is titled with its store name.

**Skipped, counted by kind and reason** (the list file says each):

- a Protein Area whose Protein reads another Organ (the new Protein Area reads the local Organ
  only), whose query does not compile as the old Castle compiled it, or that is not a query of
  Records (another source, an aggregate).
- free Record cards (`records`): unreachable in the old interface since September; the new one
  has no free card, Records are shown by an Area or a Castle.
- Sand `Overview` (a command now), source views and WGSL extension editors (opened from a
  Record), imported 3D models (their files stay with the old interface), topology effects.
- an item whose workspace, position or size does not read or is out of range, a workspace
  whose id, name or camera does not read, anything past 256 workspaces, 8,192 items or 256
  Areas, an Area whose outline the new limits refuse, and anything the scene itself refuses.

**Carried without** (listed too): the saved state of every kind not named above with a setting
(it opens as a new one: the Simulation, Transfer, Recorder, Map and Shader Castles,
and the Sands other than the Squares, texts and Todo — the Time Castle, the Terminal… —: their
new components save other things, or the same thing in another form); an IDE's or an explorer's
folders and open files and a document viewer's document and reading places (they need a grant
in the new interface: add them again); a Karma or Frequency Castle's unsaved drafts and a
Karma Castle's Simulation form (kept in another form now); a calendar's linked Area; a Kanban's
Protein that does not read; an Extension Editor's schema, its Dropdown or column mode, and
another Organ's Record; a Square's `properties` (name, event, toggles); an Area's sound, a filter
that was stopped or reads another Organ, its filter's order by the nearest date, a filter of
its Record changes alone that differs from its filter, Record changes or creation defaults the
new rules refuse; of a Protein Area: a graph layout away from the defaults (the relation view
takes the new one's) or on cards that are not a relation view, where its cards appear
(matching Areas, physics), the direction of its groups and a grouping by a property the new
cards do not have, its cards held in one group with the Area, its Records' dates on the
calendar, hidden filled properties, field labels, a height limit, a presentation's spacing and
labels, where its effects float, a card field the new cards do not have, and the Fiote,
Command or window settings of an Area that showed more than one Record; of a Record's component
made from an Area: that it was stopped, and the Area's force, filter and Record changes (the
new component is not an Area); the old `tiled` layout (no counterpart: its items come back at their
free places on a free canvas), and a tiled workspace's scroll, focus, row order and column
maximised state. **Never carried**: the active workspace (the first opens), the 3D
view and an item's elevation, rotation and material, workspace colours, the theme, the
controls' settings, shortcuts, per-item token overrides, physical workspaces, Record layouts,
focus memory, the canvas state of backend components.

**Never run, so unknown:** whether a real document reads (optional fields were taken from the
structs, not from a file); whether the Stage places thousands of imported placements well at
the first start; whether the notice shows (it is pushed before the first Content turn);
whether an imported Area's polygon matches the old one's orientation; the pin's place on a
real screen; whether an imported Protein Area's query, cards and colour rules show what the old
one showed; whether an old Area's polygon or graph layout, read from a real file, falls within
the new limits.

**Next:** a "Show the list" action on the notice.

## State (28 November, round 12; round 13's few changes are under "Round 13")

| Part | Built | Tested | Measured |
| --- | --- | --- | --- |
| Saved scene (`crates/scene`) | yes, with Member overrides of derived cards (J-22), pins with offsets, visibility rules and layers for any placement (J-23), and a workspace's 3D records — materials, a light's, terrain effect's or model's record, lighting (J-24, round 6) | 18 tests | — |
| Journal (`crates/journal`) | yes: framed ops, 50 ms durability, snapshots, recovery, undo receipts; the placement's second layout under new tags (J-23); `Sender::read_scene` (a copy made on the journal's thread, P-37); setting values nested at most 32 lists deep; the 3D records under ops 18–21 and snapshot records 9–11 (J-24) | 33 tests (+1 ignored; the random round trips now include 3D records); SIGKILL loses ≤ 0.12 ms of committed work (load 7–15) | fdatasync under build load: mean 26 ms, max 885 ms |
| Backend adapter (`src/adapter`) | yes: the Backend's revisioned rows translated for Content's bus; scalar edits journaled | adapter tests against the backend's own `Feed`; headless check: 6,012 fields equal to a fresh snapshot | headless, debug backend under load (not gate figures) |
| Components (`src/components.rs`) | yes: components installed; the relation Area declared a Protein Area, its cards from the Area's saved card definition | 2 tests | — |
| AccessKit thread (`src/access.rs`) | yes | 2 tests | tree of ~1,100–1,400 nodes |
| Program windows (`src/programs.rs`) | yes: Compositor as the Stage's extension; input; Xwayland; drops; capture; explicit sync | end-to-end test with a real Wayland client (frame offset) | ghostty smoke run |
| Fixtures (`src/fixtures.rs`) | yes: 1,300 Records, 2,000 links, the daily scene, the relation Area | 3 tests | 138 s through the engine (debug) |
| Window (`src/window.rs`) | yes: five faces (Lato Regular, DejaVu Sans Mono, Lato Bold, Italic, Bold Italic: Content's bold and italic, C-101); the relation view through the Stage's graph path with the Dynamics thread (P-27); the journal as the Stage's sink (J-21); H3 and H1 through the Stage's pointer; time to rest; per-input latency; slow frames; Content and the Cell started with the window (P-32); void phases marked (P-34); `--terminal`, `--editor`, `--elements`, `--snapshot` scenarios | 7 tests | g1, g2 (below); round 3: see "Round 3" |
| Default elements (`src/elements.rs`) | yes (P-31): seeded once per workspace, restored on the Stage's thread before the first frame, declared in Content; moves saved as pins | 5 tests, one on the null Stage across a restart | `check-elements.sh` (round 3) |
| Terminal (`window.rs`, P-33) | yes: sessions start their program through the Backend's `adapter::terminal`; a monospace face | — | `VARIANTS=terminal` (round 3) |
| Programs' fullscreen (`src/programs.rs`) | yes: a program's fullscreen request fills the output above the pinned controls | — | — |
| Thread priorities (`src/priority.rs`, `src/backend.rs`) | yes (P-28): raised where granted, else the backend lowered by 10 from the process's own nice value | 2 tests | being measured with the backend busy |
| Runtime placements (`src/adding.rs`, P-36) | yes: the Program's Stage extension `Ext` (wraps the Compositor) places what the user adds at the view's centre with new persistent ids, journals it through the Stage's own sink lane (`SharedSink`), and has Content declare it; earlier additions restored before the first frame | unit tests; a null-Stage test (store item and Castle placed, saved, declared, restored after a restart) | — |
| Store and declarations (`src/store.rs`) | yes: the store's catalogue (a composition at 1,000 × 900, CC11; the Custom Castles library; the Organ), `Op::AddItem`, the Organ's Add, `store::declare` from the World extension `Placing` | in the null-Stage test | — |
| File grants (`src/grants.rs`, P-38, P-39) | yes: the Stage's file gestures (DS-42) taken by the extension after each turn, minted on a `file-grants` thread, answered through the Stage; kept grants of pinned requesters stored in `<data>/file-grants.kept` and put back under their tokens when the Cell opens (the engine's `FileGrants::restore`); files dropped from a program onto an element granted to it for reading (`ProgramEv::DragRelease::item`); (round 10) a kept create-only grant kept read-write once its file is made (P-65, the engine's `set_on_created`) | unit tests (modes, drops by kind, the store, restore); the whole flow on the null Stage with the picker and a restart; a real Wayland program's drop onto an element | — |
| Workspace model (`src/workspace.rs`, `src/commands.rs`, P-41) | yes: workspaces (rename, create, trash as `workspace.trashed`, restore), the trash's days left, the settings saved and read back, the 121-command table, the palette's desktop commands, `RunCommand`, the bindings file (`<data>/interface.lingua`) read and saved off the Content thread, the Stage's chords for its commands; `Model::windows` from the glue's titles. Not yet: `placed`, `licences`, `overview_items`, the lesson | unit tests (workspaces, settings, the table, the file, the chords); a real Wayland program's title in the window list | — |
| Workspace switching (`src/spaces.rs`, P-44) | yes (round 6): every saved workspace a Stage workspace from the start (elements, additions, groups, camera), Content declaring its items at its first showing; `SwitchWorkspace`, `OpenWorkspace`, create (saved with its defaults, shown), trash of the shown one (its neighbour shown first), restore of one trashed before the run; the workspace commands bound (`workspace.next`, `.previous`, `.select-1`–`9`); the feed follows `WorkspaceShown`; cameras saved when the canvas leaves a workspace and at the end of an unrecorded run | unit tests (the feed follows the canvas; trash rules); the null Stage with Content: switch away and back with the camera kept, a bound command, create, trash of the shown one | — |
| Desktop basics for park mode (P-45, round 7) | yes: a new window at the shown view's centre (cascaded while the view stays) or at the shown workspace's saved Program placement of its app id (each workspace's own, also after a restore from the trash), configured to its size; each output's record (`Scene::outputs`, by the host's output name) kept and saved when its canvas shows another workspace, and its saved workspace shown at start (else the latest of its history the Stage holds) outside runs of the workloads, the start workspace's items then waiting for its first showing like the others' (the relation Area too); the trash purged at start after the retention (`trash.rs`), the journal's first batch | `Places`; a real Wayland program on the null Stage at the view's centre, then at another workspace's saved placement and size; the output's record; an output starting on its saved workspace with Content (record saved at start and after a switch); the purge (what goes and lets go, the ops replayed, the retention, a ring of reveals); a purged workspace placed nowhere and gone after a restart (journal + null Stage) | — |
| Overview's items (P-46, round 7) and live previews (P-62, round 10) | yes: when Overview opens, the Stage lists each saved workspace's saved placements with their boxes and the rectangle the Stage fits into its preview; Content names them, marks the focused one, fits each workspace into its preview and sets `Model::overview_spaces` (Elements' EL-51) in the same turn (`overview.rs`) | the preview fit (unit); `held` on the null Stage (content and boxes) | — |
| The Stage's driver settings (P-63, round 10; render's DR-79) | yes: `ANV_DEBUG=no-slab` set first in `main`; kept out of `--program` children (`launch.rs`), the start-up re-exec and terminal sessions (main's one-off in `adapter::terminal`) | `tests/driver_env.rs` (one-threaded test binary); the terminal's unit test | GPU memory at rest before/after (round 10) |
| The World of a spatial workspace (P-47, round 7; P-52, P-55 round 8) | yes (round 8: the Stage leaves and enters 3D itself on every switch, DS-63; the user's View control turns a workspace to 3D and back, `Cameras::dim` saved): a spatial workspace placed at load with its items' slabs and 3D poses, its record carriers as rows, `Stage::world_install` from the J-24 records; saved J-24 operations as `world_change`; the setting `3d.material` (scene: `MATERIAL_KEY`, only a `Value::Pid`); the Program's switch leaves 3D (`set_flat`) and enters it for a spatial workspace, the 3D camera kept and saved; the room fixture (`fixtures::room`, its model written to `<data>/assets`) and `window --room` | records and changes (unit); the room on the null Stage: installed, its model landed, shown in 3D, two saved operations changing it, flat again on Graph; the scene's `3d.material` rule | — |
| Lesson engine (`src/lesson.rs`, P-50, P-51, round 8) | yes, first slice: lessons from the handbook on the reviewed runner, on the Content thread; started by Elements' `TutorialOp::Start` from `lesson_pages`; the practice workspace created, shown, kept or discarded for good; the progress read and written on a `lessons` worker; the handbook's source and library root set before anything loads | unit tests (pages, TU35, the card, the progress file, the source rules); the null-Stage test (start from the palette's path, Next, Perform, Retry, Skip, the progress saved, Close then Discard, a start while one runs, Close then Keep, the purge's view) | the start's cost on the Content thread (below) |
| Licences (P-49, round 7) | yes: the fonts and the core's main libraries with authors and licence texts (`licences.rs`, `licenses/`), set at install | every entry carries its licence (unit) | — |
| Park-mode timeline (`programs.rs` `GlueEvents`, `window.rs` `timeline`) | yes (round 6): the run record's per-second timeline — frames, late ones by cause, Stage CPU, overruns, and the glue's commits, buffers, releases, dones, buffers held, longest hold, commit → present | — | first on fast-r7 |
| Cursor arrow (`src/cursor.rs`, P-42) | yes: the theme's Default arrow loaded at start for hosts with a cursor plane | a unit test (sizes, pixels, hotspot) | — |
| Saved groups (`adding::saved_groups`, `regroup`, P-40) | yes: the open workspace's groups made Stage groups at load (`Stage::group_rows`) | a null-Stage restart test (grouped by GROUP, saved, placed again: moved and selected whole) | — |
| Memory audit (`src/memory.rs`, `src/heap_audit.rs`, P-57, P-64) | yes (round 9): the whole sample from inside the process (smaps groups with thread stacks and glibc arenas, mallinfo2, GPU ledger and DRM, Content, threads by name, resident code pages); `--features heap-audit`: the live Rust heap by allocating thread, and (round 10) every glibc heap and thread pair with its live bytes, joined by `scripts/memory-heaps.py`; `--switch`'s rest sample after the start-up trim (round 10); `--features jemalloc` for the comparison | unit tests (groups, this process, the trim, the trimmer, the pairs across heaps) | rounds 9 and 10 (below) |
| Trim after start-up and releases (`src/memory.rs`, P-58) | yes (round 9): a lowered `trim` thread, `malloc_trim(0)` 8 s after start and after ≥ 16 Content releases (checked 2.3 s after a switch); `--no-trim` | unit test (one trim per burst) | round 9 (below) |
| Moving the selection to another workspace (`adding.rs`, `commands.rs`, J-25, P-61) | yes (round 9): `Scene::can_move`; `item.move-to-workspace-1…9` (Mod+Shift+N) → the Stage's DS-78 queue → checked on a `workspace-move` thread against the journal's copy → refused or saved (one batch) and carried out | scene tests; the ops and refusals (unit); the Stage's side in shell's `moves_null` | — |
| Picker's last folders (`folders.rs`, P-59) and `view.spatial`/`view.flat` (P-60) | yes (round 9) | unit tests (the list, the writer, a damaged file; the table) | — |
| Park mode's start-up (Seat's one-off, 27 November): `CAP_SYS_NICE` (`src/caps.rs`, P-66), programs at the base nice (`launch::at_base`, P-67), `window --host drm` (P-68) | yes: the capability's ambient and inheritable sets cleared on the main thread right after the re-exec, before any thread, the permitted and effective sets kept for the queue's ladder and P-28's raise; Xwayland and `--program` children started at the process's base nice; raised threads marked `SCHED_RESET_ON_FORK`, so the Stage's workers start at nice 0; the displays themselves through `lince_host_drm::open` on the raised Stage thread; the run record's `priorities` gains `queue_priority`, `capabilities` and `children` (name, nice, capability sets), and the record gains `host` (on the displays: direct and overlay frames, the GPU floor read only) | `tests/children.rs` (harness = false: in a user namespace the NixOS wrapper's state leaks into a launched program without the clear and not after it, from the main thread and a later thread; a program started from a thread below the base starts at the base); `caps::tests`; `config::tests` (`--host`) | never run on the displays here; the owner tries it in a real Park session |
| The boards (`src/boards.rs`, P-69, round 11) | yes: `lince_boards` installed in Content (one notice log for every bell, panel and toast stack); the bell, the panel and the toasts seeded once per workspace as ordinary pinned elements (the bell revealed by the corner mark after the toolbar's controls, following "Always show controls"); the calendar, the assertion view and the ontology in the store, saved with their view state; today at start and local midnight; the shown workspace's Protein Areas for calendars; N6/N17's events between the boards and the workspace components; Boards' round-3 field ids 55–62 | unit (seeds, settings round trips, today); the null Stage: the elements pinned, the bell revealed by the corner and opening the panel, a notice toasting; a calendar added, its settings and a month's change saved, restored on that month | — |
| Saved view state (`src/saving.rs`, P-69) | yes: any component's settings read at the end of each Content turn that ran component code and saved, what changed only, as a batch of group 0 | unit (the diff); the calendar's null-Stage test | — |
| Todo and Kanban in the store, the components' settings saved (`src/component_settings.rs`, P-75, round 11) | yes: Todo (520 × 540) and Kanban (4,760 × 720) store kinds; a Todo's settings, a Kanban's query and an editor's picked file saved through the saver and restored | unit (round trips, defaults, a new board's query reads) | — |
| The component crates' table (`store::COMPONENTS`, P-69) | yes: one line per component crate (its kinds, defaults, declaration, forgetting, starting settings, seed marker and ops), the pattern Records and Life follow; every component crate's `FIELDS` checked against `fields::FIELDS` | `fields::every_component_field_has_an_id` | — |
| The threads' drafts (`src/drafts.rs`, P-72, round 11) | yes: Boards' drafts saved to `<data>/thread-drafts.json` (owner-only, atomic, a lowered writer, at most every 250 ms) and restored at start, refusals as notices; an unreadable file kept and nothing saved that run | unit (round trip, the file, a burst saved once, a bad file kept) | — |
| Undo receipts (`crates/journal`, `crates/scene`, P-71, round 11) | yes: the journal thread keeps labelled receipts of every user action beside its scene, `Sender::undo(redo)` in queue order, redo cleared by a new action | scene and journal tests | — |
| Undo and redo in the program (`src/undo.rs`, P-71 part 3, round 11) | yes: `edit.undo` (Ctrl+Z) and `edit.redo` (Ctrl+Shift+Z) reach the Stage's UNDO/REDO; the extension asks the journal on the Stage's lane (held behind a workspace move being checked), replays in shell's DS-84 order (`Stage::replay`, the Program's additions and `remove_unsaved`, `Stage::replay` again), Content declares what came back and removes what went (placements only); notices for nothing to undo, conflicts, an undo in a workspace no output shows, ops that show from the next start. Not yet: the notice's Show, the palette's labels | null Stage (the DS-84 order), Content (an undone addition removed, notices), notices | — |
| Shell's C2 at load (P-77, round 11; stage DS-85, DS-86) | yes: each workspace's arrangement through `set_arrangement` once its members are placed; each placement's whole flags through `set_item_flags` / `set_window_flags` after its id and pin (additions, restored placements, default elements, 3D carriers, windows' saved places), the fills mapping gone; the table's tiling, width, directional focus and move, per-item state and Tiled view commands run on the Stage, with `layout.*`, `item.cycle-width-back`, `item.minimize` and `item.move-*-arrow` added. Not yet: flags for the relation Area and its saved members | the table's mappings; elements' flags | — |
| Runs (`src/adapter/runs.rs`, P-76, round 11; Content's C-122) | yes: `Request::Run` read by a component's parser in `runs::RUNNERS` (with Content's id → uid), each run its own task, at most 4 previews at once; `Request::Stop` answered at once with `Receipt::Stopped` (the flag set, the task aborted); progress latest-only, at most one per 16 ms per run, the newest before `Receipt::Done` with the run's data; `RunCtx::changed` for readings that follow the data; Karma's Simulation service installed at the adapter's start. No component's runner yet (Life's comes next) | unit: a stopped run's work ends, previews take turns and end with their data, progress coalesced, the data's changes followed | — |
| F5 effects on items (`src/effects.rs`, P-73, round 11) | yes: the adapter's effects query held in Content; every Area or Record card showing such a Record gets its program (the rule its quantity matches, else the fallback; the product's `ShaderInputs` programs rewritten for the subset with the user's lines kept), shown on every canvas view through the extension, changed or hidden as the Record changes; report `(record, source_revision)`. Not yet: the editor (`effect_doc`, live preview, saving through `SetExtension`), mesh and volume effects, the albedo rule (a World accessor) | stage double (match, quantity change, gone), the product's programs pass the subset's check | — |
| Overview after a move (P-70, round 11) | yes: after every carried-out move the Stage thread posts Overview's items and previews to Content (`Adder::content`, `Ext::moved`) | the null Stage: a checked move saved and Overview's items following it (`a_carried_out_move_refreshes_overviews_items`) | — |
| Custom Castles (`src/castles.rs`, P-37) | yes: Content's outbox drained; capture (items, linked Areas, layout children, group families; ≤ 256), files in `<data>/custom-castles` (journal snapshot format; 4 MiB, 256 files, 32 MiB), Add with new ids, answers through the poster, on a `castles` thread that sleeps until asked | 7 unit tests and the null-Stage test | — |
| F5's editor (`src/effect_editor.rs`, P-78, round 12) | yes: a Record's effect program in a code editor item (`effect-editor`, saved by the Record's uid), previewed as it is typed with the check's findings on its lines, saved through the adapter's `save-effect` (the engine's `SetExtension` at the next revision); a refused save stays changed and says why | 4 tests, one the whole flow on the stage double; adapter tests | — |
| F5's albedo rule (`src/adding.rs`, `effects.rs`, `spaces.rs`, `world3d.rs`, P-85, round 12) | yes: a mesh effect shows as the material its card's placement names while the workspace shows in 3D, else on the card; matched again in the same extension turn as any change of a World's records, hidden first | 1 test on the null Stage (a material removed while its effect shows, its slot taken by another) | not on a GPU (3D is paused) |
| What the Program says in a line (`src/notice.rs`, `undo.rs`, P-79, round 12) | yes: `World::notices` said through the workspace components' transient notice at the end of a Content turn; undo's "Show"; the palette's undo names | 2 + 1 + 1 tests | nothing at rest (one emptiness test a turn) |
| The desktop session (`src/config.rs`, `window.rs`, P-82; the Program's commands by key, P-84; round 12) | yes: `window --session`, "Log out of Park" (Mod+Shift+E); the package `lince-interface-park` for the Park module, evaluated, not built | 2 + 1 tests | not run as a session (never on the owner's displays) |

Figures under the lock, g1 (25 November; `target/next-runs/g1`; lince-interface @f1c46a03, the
graph path, debug backend, frame path at opt-level 3, in its own scope (P-29) at nice 5; Niri
window 1,920×1,052 at 60 Hz; load 1–5, package 88 °C; median of 3):

- H3: first frame showing the saved scene 428 ms, Cell open 1.32 s, cards shown 1.52 s, first
  live content 1.53 s; the layout rests 0.5 s after the cards show and 10.7–11.0 s after a drag;
  pan and drag 0 late (GPU p50 3.7 and 5.0 ms); zoom per step 32/32, p95 24.0 ms; local echo
  p95 19.2 ms (gate 33.4 ms); input device → flip p50: motion 16.2 ms, wheel 7.4 ms, key 2.6 ms;
  no input lost a period; no overrun but the start-up compose (9.2 ms).
- H1: the card picked up by the pointer at the overview; drag+pan and settling 0 late (GPU p50
  6.5 ms, p99 10–13 ms); rest 0.5 s after the cards show and 10.6–10.9 s after the drag (the last
  5 s: 30–60 bodies creeping at about 17 units/s); Dynamics steps max 2.4 ms, 0 late ticks.
- The smoke runs' compose stalls (0.6–1.9 s) did not recur under the lock in the scope: they
  were the machine (swap and IO pressure).
- Priorities with the backend busy (p1, p2): 6 busy tasks, no difference; 12 busy tasks (the
  backend tops out at its 4 SQLite workers), off → on: lost periods 0.26% → 0.10%, frame
  interval p99 28–31 ms → 20 ms, echo max 36 → 21 ms, overruns 2 → 0.

Session g2 (25 November evening; `target/next-runs/g2`; @d829e2f3 with Dynamics' local reheat,
21cecd57; same conditions): the layout rests about 2.4 s after a drag (H3 2.43–2.61 s, H1
2.25–2.55 s; 10.7 s before the reheat); at rest the frontend does no work: 10.7 ms of CPU and 318
wakeups a second in all, every one of them the backend's (the Cell's runtime threads 172/s, its
SQLite workers 137/s; the Stage, Content, Dynamics, raster, access and journal threads 0);
typing while the canvas moves: key → flip p50 15 ms, p95 22 ms, no period lost. One run's echo
phases ran while Niri was not showing the window (frames never presented, latch → flip 991 ms,
the host's timeout): left out.

### Round 3 (25 November, evening)

Tests at the round's commit: lince-interface 65 pass, 4 ignored (23:54); the Stage's lib and null
tests 289 pass in 22 binaries (23:25, covering the Stage's `dyn_watch`).

- Default elements (P-31), `check-elements.sh` under the lock (21:44, debug backend, 1920 × 1052
  window at 60 Hz; `target/next-runs/r3-elements`): seeded once (8 placements), restored in every
  later run exactly where the saved pins put them (corner mark (11, 1041), toolbar (380, 1028));
  first frame 385–435 ms, elements live (the corner mark's hit map in a flipped frame) 418–479 ms,
  Cell open 0.96–1.17 s (1.32 s in g1: it now opens in parallel, P-32). The move and the removal
  of that run pressed the toolbar between its controls, where it is transparent: the presses
  reached a graph card under it (dragged, then removed; neither is saved). Fixed (the press is on
  the Edit toggle) and run again at 23:00 (`target/next-runs/r3-elements-2`, the window on the
  1366 × 768 laptop panel, 1366 × 740): the toolbar moved (one batch, its pin), came back where it
  was put after a restart, moved back (one batch), was removed by the user's path (Ctrl + right
  click, Delete, the dialog's Delete from the keyboard: one batch) and stayed removed after a
  restart (7 elements). First frame 355–599 ms, Cell open 0.81–0.97 s; elements live 841–1100 ms,
  later than at 21:44 (418–479 ms): Niri opened that window off screen on the narrow panel until
  `window.sh` focused it, and a window it does not show composes frames it never presents (the
  record now has `first_presented_ms`, and `window.sh` focuses the window as soon as it exists).
  To confirm with the next build.
- Programs natively under Niri (`programs.sh`, 22:02–22:08, the machine not quiet: builds
  running, see `not-quiet.txt`; `target/next-runs/r3-programs`): Firefox 160 with a fresh profile
  playing the local 1080p60 H.264 video, windowed (1920 × 967): 60.0 frames a second decoded,
  dropped 17 (13–99) of about 1,700 in 28 s, Firefox's process tree 0.69 cores (0.59–0.90);
  fullscreen: one run played (98 dropped of about 2,100, 0.23 cores), two stalled paused after the
  transition (the page now resumes playback); vkcube ran at the display's rate (its timing record
  was lost to a missing `bc`; fixed). The same inside lince-interface is the next step.
- Terminal and editor (`VARIANTS="terminal editor"`): `target/next-runs/r3-te`.
- The graph path and H1 with the debug backend: `target/next-runs/r3-debug`.

### Round 4 (26 November)

Conditions: the HDMI output was disconnected, so every window ran on the laptop panel (eDP-1,
1366 × 768 at 60.06 Hz; the window 1366 × 740), in the scope (P-29), at nice 5; the fast build is
`target/next-runs/bin/lince-interface-fast-r4` (built 00:29–00:55 from 178e9ebe plus the working tree,
which then held Dynamics' mid-edit pre-layout: its graph-layout figures are not Dynamics' own;
`main` asked for a rebuild after Dynamics commits). From now on `build-measure.sh build` writes
the tree it starts from beside the binary (`lince-interface.tree.txt`).

- **The elements-live figure was the harness** (`check-elements.sh`, fast build, 01:01–01:12, not
  quiet: the Compositor's lince-interface test build compiled; `target/next-runs/r4-elements`): elements
  live 1–19 ms after the first presented frame in every run — runs 2–4: first frame 341–367 ms,
  first presented 349–386 ms, elements live 368–387 ms; the cold first run 744 / 771 / 790 ms.
  At 23:00 the window had not been shown (first presented was not recorded then). Content starts at
  329–355 ms; with the optimised backend the Cell opens in 367–410 ms (debug: 0.81–1.17 s). Every
  pinned element was where its saved pin puts it after each restart; the toolbar moved 240, −160
  and back (one batch each). The removal now goes the user's way with EDIT_BODY — the Edit toggle,
  a press on the toolbar's body between its controls (selected), Delete: after the press nobody
  held the keyboard, so Delete reached the Stage's binding and opened the dialog (Tab, Return: one
  batch); the toolbar stayed removed after a restart (7 elements).
- **Idle at true rest** (`main` asked after the Compositor's 12 s hold showed 20–25 ms/s; fast
  build, 02:04–02:07, quiet; `target/next-runs/r4-idle`): the cards run's idle phase, 5 s after the
  rest watch reported rest: 0.73 ms/s and 3 wakeups/s in all — the measuring main thread 0.64 ms/s
  with no wakeup, the backend 0.05 ms/s (1/s), `blocking-1` 0.04 ms/s (2/s); every frontend thread
  (stage, content, dynamics, present0, watchdog, journal, and the nested host's readers `wl-tap`,
  `wl-seat`, winit's `pump_events`) did nothing. 40 s holds started at start-up: 8.3–8.4 ms/s and
  52 wakeups/s with or without `--compositor`, all of it the start-up layout settle (about 2.8 s:
  dynamics 5.3 ms/s, stage 1.7, the readers 7–8/s each over the 40 s); the Compositor's 12 s hold
  overlapped that settle. A hold meant as "at rest" must start after the rest watch's last change
  to rest.
- **Cards on the clean fast build** (`target/next-runs/bin/lince-interface-fast-r4b`, HEAD 5f8970bb with
  Dynamics' 8bbdec1b; its tree in `lince-interface-fast-r4b.tree.txt`; 04:17–04:20, quiet, 3 runs,
  `LINCE_DYNAMICS_TRACE=1`, trace in `target/next-runs/r4b-cards/cards-*.json.err`): first frame
  308 ms (302–643), Cell open 299 (291–571), cards shown 489 (488–852), first live content 505
  (495–862); the layout rests 1,894 ms after the cards show and 1,923 ms (1,889–1,959) after the
  drag's release; pan 99.6 % on time (1 late, never two in a row), GPU p50 1.73 ms, p99 5.65, Stage
  CPU p50 0.36 ms; zoom and drag 100 % (drag GPU p50 2.04 ms); local echo p50 13.4 ms, p95 20.3 ms;
  typing while the canvas moves 100 %; idle 0.72 ms/s, 3 wakeups/s.
- **Rest after a drag: 15.4 s** in the same cards run (2.8 s after the cards show; session D's 2.3–2.6
  s after a drag): Dynamics could not reproduce it on its committed code (1.63–1.72 s in a bench
  that mirrors the run) — most likely its mid-edit pre-layout in this binary. To rerun with a fresh
  fast build and `LINCE_DYNAMICS_TRACE=1` (its per-second trace in each run's `.err`).

### Round 5 (26 November)

Conditions: the laptop panel (eDP-1, 1366 × 768 at 60.06 Hz; the window 1366 × 740), in the scope
(P-29), at nice 5, quiet unless said; the binary `target/next-runs/bin/lince-interface-fast-r4b` (as
`main` agreed, so the figures match round 4's cards); 3 runs each, medians (range).

- **The window set** (`target/next-runs/r5-fast-window`, 05:04–05:15, `LINCE_DYNAMICS_TRACE=1`):
  H1 drag+pan 100 % on time (0–1 late of 244), Stage CPU p50 0.66 ms, GPU p50 2.02 ms (p99 6.1),
  settling 100 %; the layout rests 1,879 ms (1,733–1,932) after the drag (round 4's 15.4 s did not
  recur); motion device → flip p50 15.1 ms, p95 23.2 ms. Terminal: key device → flip p50 2.9 ms,
  p95 10.7 ms; `seq 1 100000` 56 ms at 117 ms/s of CPU. Editor (100,000 lines): scroll 100 % on
  time, wheel p50 3.2 ms; typing key p50 5.7 ms, p95 12.1 ms. Start-up: first frame 308 ms, Cell
  open 270–310 ms, cards shown about 490 ms. **Images: 0 of 100 landed** — the workload's camera
  (fit at 0.333 on this panel) kept every picture a summary (P-43, fixed for the next build).
- **Programs on r4b** (`scripts/programs.sh`, after two script fixes: the play time read bash's
  `SECONDS`, so runs were 8 s; `lince_firefox` waited for the quality server, so the in-lince
  Firefox run had never finished; `target/next-runs/r5-fast-firefox`, `r5-fast-vkcube`, 05:44–06:03):
  Firefox windowed natively 59.99 fps decoded, 14 (12–15) dropped of about 2,040 (0.7 %), 0.87
  cores; **inside lince-interface 292 (267–350) dropped of about 2,400 (12 %)**, 0.94 cores, lince-interface
  142 ms/s and 6,600 wakeups/s, its frames 100 % on time, GPU busy 0.41 (native 0.59) — about
  5,500 commits and frame-dones a second: render's DR-52 (90d39ccd) found the cause, a commit asking
  only for a frame callback answered at once on the nested host, so Firefox spun. The fullscreen
  variants never went fullscreen (`requestFullscreen` needs a gesture): they run with `--kiosk`
  now. vkcube natively 59.9 fps; inside lince-interface 3,597 commits for its 1,800 frames, lince-interface
  62 ms/s and 850 wakeups/s. The rerun on a fast build with DR-52 follows.

- **Park mode on the fast build from 69519436 with render's DR-52** (`target/next-runs/bin/lince-interface-fast-r5`,
  its tree beside it; `r5b-firefox`, `r5b-vk-mpv`, `r5b-images`, 06:42–07:06; 3 runs each):

  | | Native under Niri | Inside lince-interface |
  | --- | --- | --- |
  | Firefox windowed: dropped | 10 (8–12) of ~2,040, 0.49 % | **stalled**: 0 reported, but 181 commits in 40 s (≈4.5/s) |
  | Firefox fullscreen (`--kiosk`): dropped | 180 (149–593), 8.9 % | stalled as windowed |
  | Firefox's cores / GPU busy | 0.85 / 0.60 | 0.38 / 0.01 |
  | vkcube | 59.95 fps (59.64–59.97) | 3,597 commits for 1,800 frames (all shown) |
  | lince-interface CPU, wakeups/s | — | Firefox 1.8 ms/s, 40/s (idle: it does not paint); vkcube 65 ms/s, 898/s; mpv 71 ms/s, 1,067/s |

  Firefox has 3 surfaces (a toplevel, two subsurfaces): the 5,500 commits a second of r4b were a
  spin, not many surfaces. After DR-52 an owed frame callback on an idle output is not answered
  (≈2 a second), so Firefox stops painting while its page still reports every frame decoded
  (`getVideoPlaybackQuality` counts decoding, not display; `programs-summary.py` now prints the
  glue's commits per second, the figure that shows painting). Render has it as its top priority;
  rerun this set on a fresh build after its fix. **mpv's drop counts are missing**: the
  Compositor's `mpv-stats.lua` dumps at `end-file`, after `--length` has ended playback, when only
  `display-fps` is left — dump on a timer at `PLAY_SECONDS − 1` instead.
- **Images on the same build** (P-43): 56 pictures shown at zoom 0.5 landed in 236 ms (218–250),
  90 fetches, 0 refused, 12.6 MB.

### Round 6 (26 November)

Conditions: the laptop panel (eDP-1, 1366 × 768 at 60.06 Hz; the window 1366 × 740), in the scope
(P-29), at nice 5, under the lock with the build cap on (07 §4: guarded builds share one core while
a measurer holds the lock); the binary `target/next-runs/bin/lince-interface-fast-r6`, built 07:18–07:38
from a **clean snapshot of f1d69966** (render's DR-55, 443fdd38, included; `scripts/build-snapshot.sh`,
its tree beside it); 3 runs each, native and inside interleaved in each hold; medians (range).

- **Firefox paints inside lince-interface again** (DR-55; one windowed run first, `r6-ff-check`, 07:43):
  its video subsurface 4,899 commits, 2,496 frame dones (59.4/s) and 2,390 buffers (56.9/s) in
  42 s — two commits a frame (a buffer and a callback-only commit), never starved.
- **The park-mode table** (`r6-firefox` 07:51–08:01, `r6-vk-mpv` 08:03–08:11):

  | | Native under Niri | Inside lince-interface |
  | --- | --- | --- |
  | Firefox windowed: dropped | 11 (10–19) of ~2,100, 0.52 % | 130 (115–195), 5.4 % |
  | Firefox `--kiosk`: dropped | 230 (167–577), 11.3 % (Niri's fullscreen path) | 75 (15–98), 3.5 % |
  | vkcube | 59.89 fps (59.87–59.98) | all 1,800 frames presented at 60/s |
  | mpv (its own counts from 3 s to 29 s) | 0 dropped (0–1) | 0 dropped |
  | glue commits a second | — | Firefox 117.7, vkcube 89.9 (2 a frame), mpv 299.9 (3 surfaces a frame) |
  | program's cores | Firefox 0.85, vkcube 0.03, mpv 0.67 | 0.83, 0.03, 0.66 |
  | GPU busy share | Firefox 0.56, vkcube 0.15, mpv 0.41 | 0.38, 0.21, 0.52 |
  | lince-interface CPU, wakeups a second | — | Firefox 74.5 ms/s, 1,422/s; vkcube 61.4, 868; mpv 71.2, 1,065 |
  | lince-interface frames on time | — | 99.91 % / 100 % / 100 % |

  By thread inside, Firefox: stage 47–54 ms/s at 532–591 wakeups/s, present0 8–10 ms/s at ~57/s,
  the nested host's readers `wl-tap` and `wl-seat` 5–6 ms/s at ~230/s each, `pump_events` 4 ms/s
  at ~200/s, watchdog 1.9 ms/s at ~125/s (`programs-summary.py` prints each run's table).
  Round 5 counted lince-interface inside the program's cores (its command line names the program):
  `programs.sh` now counts from the `sh -c` lince-interface starts it with.
- **Firefox's drops inside lince-interface come in bursts** (`scripts/programs-timeline.py`): 2–4 a
  windowed run of 2–4 s each at 20–28 drops a second, at different times in each run; native
  windowed has none (a 5–7-drop second at ~28 s of playback in every run, native and inside: the
  video or Firefox). No burst lines up with a late Stage frame or a watchdog overrun. `main`'s two
  hypotheses — late buffer releases, or frame callbacks out of phase with Firefox's two requests a
  frame — are told apart by the run record's new `timeline` (per second, the busiest surface's
  commits, buffers, releases, dones, buffers held, longest hold, commit → present) and
  `video_trace` (per frame callback: its vblank, the gap to the next buffer, whether it made the
  next latch, the latch that took it, the predecessor's release), first on fast-r7.
- **The r6 runs all had the first build cap on** (07:45–09:00), whose default 100 ms period
  released the capped builds at every 100 ms boundary, phase-locked against the vblanks: while the
  phases lined up the Stage handled flips 2–5 ms late at every sixth vblank, leaving vblanks with
  no frame that are not counted late (the 3D workstream's finding). The beat is about 17 s and
  r6's bursts inside lince-interface come about 16–17 s apart (8.8 → 24.8 s, 20.8 → 36.8 s since
  launch in run 2; 9–12 → 26–27 s in kiosk run 1), so they are suspect. The cap now runs at idle
  priority (`lince.slice`, `cpu.idle`) in 10 ms periods; fast-r7's runs took a fresh hold.
- **Verdict on fast-r7** (`lince-interface-fast-r7`, clean snapshot of 9c5f308e with render's DR-57;
  `r7-firefox`, 09:16–09:22, fixed cap; Firefox windowed, native and inside interleaved, 3 runs):
  **parity** — dropped 14 (12–18), 0.69 % natively against **16 (9–25), 0.67 %** inside; no bursts
  left (only the 5–9-drop second at ~28–31 s of playback that native has too). Commits 120.0 a
  second; Firefox's cores 0.68 / 0.72; GPU busy 0.51 / 0.34; lince-interface 81.9 ms/s and 1,445
  wakeups/s, frames 99.96 % on time. The compositors' cost: Niri alone natively 91.7 ms/s and 325
  wakeups/s, Niri and lince-interface inside 157.9 ms/s and 1,710/s (read passively from `/proc`). The
  video surface's trace outside that second: callback → next buffer p50 1.4–1.9 ms, p95 2.4 ms, no
  buffer missing the next latch, dones and buffers 60 a second, at most 2 buffers held, 0.2–0.4
  vblanks a second without a Stage frame — neither late releases nor the callbacks' phase. The
  gap left is the resources (wakeups 5.3 times Niri's): render is coalescing the nested host's.

### Round 7 (26 November)

- **The park-mode table on fast-r8** (`lince-interface-fast-r8`, a clean snapshot of 698d23eb with
  render's DR-59 wake coalescing, 97fa495f; `target/next-runs/r8-firefox2` 11:46–11:56 and
  `r8-vk-mpv` 11:58–12:07, the fixed cap; 3 runs each, native and inside interleaved in each
  hold; lince-interface's window `window0` 1920 × 1052 at 60 Hz on the HDMI monitor, in its scope at
  nice 5; load 1.1–2.7, package 69–93 °C, median 82). Medians (range); `summary.txt` in each
  directory. (`r8-firefox` is void: programs.sh ran outside the development shell, so lince-interface
  did not start, missing libxkbcommon. Run it as `nix develop .#interface -c
  crates/interface/scripts/programs.sh …`.)

  | | Native under Niri | Inside lince-interface |
  | --- | --- | --- |
  | Firefox windowed: dropped | 12 (8–15), 0.57 % | 16 (13–21), 0.67 % |
  | Firefox `--kiosk`: dropped | 261 (0–621), 12.8 % (Niri's fullscreen path) | 15 (9–1,156), 0.63 % |
  | vkcube | 59.47 fps (58.94–59.93) | 1,800 frames at 60/s, all on time |
  | mpv (its own counts) | 0 dropped | 0 dropped |
  | commits a second inside | — | Firefox 120.3, kiosk 120.8, vkcube 89.9, mpv 299.9 |
  | program's cores | Firefox 0.85, kiosk 0.48, vkcube 0.03, mpv 0.69 | 0.85, 0.85, 0.02, 0.69 |
  | GPU busy share | 0.54, 0.32, 0.12, 0.45 | 0.30, 0.44, 0.18, 0.51 |
  | lince-interface CPU, wakeups a second | — | Firefox 73.7 ms/s, 705/s; kiosk 67.2, 709; vkcube 48.9, 423; mpv 52.5, 483 |
  | lince-interface frames on time | — | 99.96 %, 99.88 %, 100 %, 100 % |
  | the compositors' cost | Niri alone: Firefox 89.7 ms/s, 326/s; kiosk 18.3, 74; vkcube 94.4, 213; mpv 106.7, 342 | Niri + lince-interface: 155.7, 960; 153.9, 977; 158.3, 695; 155.1, 721 |

  By thread inside, Firefox windowed: stage 56–62 ms/s at ~463/s, present0 9–10 ms/s at 59/s,
  `pump_events` 3.6–3.9 ms/s at ~178/s; the nested host's readers and the watchdog's wakeups are
  gone. Against round 6/7, lince-interface's wakeups halved (Firefox 1,445 → 705/s, vkcube 868 → 423,
  mpv 1,065 → 483) and its CPU fell (81.9 → 73.7, 61.4 → 48.9, 71.2 → 52.5 ms/s). Niri's own cost
  inside is about its native cost, so the gap left is lince-interface's own, mostly the Stage thread
  (about 7.7 wakeups a frame of a 60 Hz video). One outlier: kiosk inside run 1, where the Stage
  made a frame at every other vblank for the whole run (frame interval p50 33.3 ms, GPU p50 4.1 ms
  against 2.1 ms in runs 2–3) and Firefox followed at 31 buffers a second (1,156 drops); told to
  render through `main` (`programs-timeline.py target/next-runs/r8-firefox2 firefox-lince-fs-1`).

- **The debug half of the workload set** (`measure-window.sh`, 3 runs each, inside the dev shell,
  the watcher armed; the debug-backend build `lince-interface-debug-r8`, 38647b8d plus other
  workstreams' uncommitted work (its tree file beside it), `r8-debug-a`/`-b` 13:09–13:25; the fast
  build `lince-interface-fast-r8`, `r8-fast-a`/`-b` 13:27–13:35; window0 1920 × 1052 at 60 Hz):
  every phase on time in every run of both builds (pan, zoom, drag, H1 drag+pan and settling,
  local echo, typing while moving, terminal typing and flood, editor scroll and typing, images
  landing and pan). Debug backend → fast: first frame 474 → 346 ms, the Cell open 1,154 → 411 ms,
  cards shown 1,448 → 605 ms; the layout rests 1.9 s after the drag in both; local echo p95 20.1 ms
  in both; at rest 0.86 → 0.71 ms/s and 4 → 3 wakeups/s; the 100 pictures landed in 4,091 → 322 ms;
  editor wheel p50 2.8 → 2.4 ms, typing key p50 3.6 → 2.4 ms; terminal key → echo on screen p50 1.8
  → 1.3 ms, `seq 1 100000` 56 → 51 ms. `summary.txt` in each directory.

- **The kiosk rerun on render's DR-62** (`lince-interface-fast-r9`, a clean snapshot whose tree file
  names d282bff7, containing ff5464fb; `target/next-runs/r9-kiosk` 14:06–14:12, the fixed cap, the
  watcher armed, 3 runs interleaved): `--kiosk` inside 27 (17–33) dropped, 1.15 %, against 304
  (248–430), 14.9 % natively; no 30 Hz lock-in in any run (round 7's fs-1 had one). The drops are
  the page's start (about 4 s) and the video's own second near 32 s; outside them the video
  trace has done → buffer p50 1.7 ms and p95 2.7–3.0 ms, no buffer missing its latch, dones and
  buffers 60 a second, 0.9–1.9 vblanks a second without a Stage frame. lince-interface 65.8 ms/s and
  656 wakeups/s (stage 50–53 ms/s at ~405/s); Niri + lince-interface 154.9 ms/s and 929/s.

### Round 8 (26 November, afternoon)

- **The kiosk rerun on DR-62** was done by the seventh agent (above, fast-r9).
- **The handbook's source is never the owner's configuration** (P-51; the practice crate's
  one-off, 7f7b4ba7, with a child-process test against a poisoned configuration directory).
- **The lesson engine's first slice** (P-50; 3430e993 and the round's next commit): lessons from the
  handbook on the reviewed runner, the practice workspace created and shown, kept or discarded for
  good, the progress on a worker, Elements' `TutorialOp::Start` and `lesson_pages`. **Its start on
  the Content thread** (the null-Stage test, `--nocapture`; the debug test build, the frame path's
  crates at opt-level 3, the workspace components and `lince-practice` unoptimised; load 6.5–7.7, 3
  runs): the start itself 155 µs (98–160: the page resolved, the runner, the practice workspace
  asked for, the card set), then the turn that builds the card 14 µs (13–121). Not measured on a
  fast build yet.
- **Spatial workspaces through the Stage's own 3D switch** (P-52, shell's DS-63), the **3D camera's
  keys** bound (P-53, shell's DS-68), the **palette's edit toggle** reaching the Stage (P-54), and
  **programs not responding** fed to the model (the Compositor's ab24c6cf, Elements' d512235a).
- **The hidden workspace's memory** (P-56, `window --switch`; `lince-interface-fast-r10`, a clean
  snapshot of 236f1055; `target/next-runs/r10-switch` 17:12–17:14, under the lock, the watcher
  armed, 3 runs, window0 at 60 Hz; samples before / after the switch's first frame / 3 s later):
  leaving the 1,000-card relation view for an empty workspace, Content lets go of what it built
  for it within 3 s (built items 92 → 92 → 0, live row nodes 721 → 721 → 0; its 1,012 item
  declarations stay), and builds it again on the way back by the switch's first frame (0 → 92,
  721). The process's RSS does not fall: 240–241 MB, +0.2–0.3 MB across the switch away and
  +0.1–0.2 MB back (anonymous 139–142 MB, file-backed 99–101 MB): what Content frees stays in
  the allocator for reuse. The GPU's memory is constant: 133,104 KiB total and 130,920 KiB
  resident (i915 fdinfo) before and after every switch (the Stage's arenas are allocated once).
  Every switch frame on time: away Stage CPU 0.28–0.53 ms, GPU 0.33–0.50 ms, latch to
  presentation 5.5–8.0 ms; back (the whole view drawn again) Stage CPU 0.62–0.76 ms, GPU
  2.88–2.90 ms, latch to presentation 14.5–17.6 ms; no late frame in either phase. So Content does
  not keep a hidden workspace's built state for ever; returning its memory to the system (the
  allocator's trimming, or Content's chunks as one arena) would be Content's item if RSS matters.

### Round 9 (26 November, evening)

- **The memory audit** (P-57; `scripts/memory-audit.sh`, `memory-summary.py`, `memory-code.py`;
  `target/next-runs/r11-mem` and `r11-audit`; fast-r11 = a clean snapshot of 41ce7d86, window0 at
  60 Hz, under the lock, the watcher armed, 3 runs (heap-audit 2), medians). The cards session
  rests at **230.8 MiB**: glibc's thread arenas 117 resident, the binary's code 69.5 (of 239 MiB of
  functions) and read-only data 23.3, the Vulkan driver 4.7, libc 4.1, thread stacks 2.0 (51
  threads), other anonymous 6.5; glibc 106.5 MiB in use + 33.5 free; GPU 86 MiB by DRM (the Stage's
  ledger 15.5). **The Rust heap is only 31 MiB** (the Cell's runtime 10.6, the Stage 6.7, the Cell's
  opening 3.9, Content 3.1, main 2.4, Dynamics 1.8, the handbook 1.1, fonts 0.6); **the other 76–77
  MiB in use are C allocations** (GPU driver, SQLite, native libraries), the same in every session.
  Pictures add 15 in use (the fetched bytes, counted on the Cell's threads) and 10 free; one vkcube
  window adds 11 free and 2 of code. Resident code by crate: engine 7.3, nucleus 4.4, store 4.3,
  tokio 3.3, serde_json 3.1, protein 3.1, the Stage 2.5, naga 1.3, netlink + rustls + iroh ≈ 3,
  tract 0.5; the frontend about 8 of the 69. In the binary, 80 MiB of functions are copies of the
  same instantiation (same name and size, no LTO and 16 codegen units), ML crates (tract, candle,
  ndarray, rustfft…) 14.9 MiB and network services (iroh, quinn, h2, rustls, netlink, openidconnect,
  rmcp…) 6.8 MiB, mostly never resident.
- **The trim** (P-58; trim and `--no-trim` interleaved, 3 runs): 3 s after leaving the workspace
  212.6 vs 232.0 MiB (cards), 230.0 vs 258.4 (pictures), 217.1 vs 234.1 (vkcube); a trim 2.3–4.4 ms
  on its thread, returning 14–17 MiB; no late switch frame once the checks are delayed (the first
  version's turn-end poke made one late frame in 2 of 3 pictures runs). A trim at the end of a
  no-trim run returns 17–24 MiB: the start-up's garbage, now trimmed 8 s after start.
- **jemalloc against glibc** (both with the trim, `r11-jemalloc`, 3 runs; MiB at rest → 3 s after
  leaving): cards 220.0 → 217.5 against 229.0 → 212.6; pictures 236.9 → 234.2 against 261.4 →
  230.4; vkcube 224.2 → 220.3 against 232.1 → 216.9. jemalloc's own count at rest: 41 allocated,
  59 resident, 14 metadata. Not chosen (P-58): glibc with the start-up trim is lower at rest too.

### Round 10 (26 November, night)

Binaries: `lince-interface-fast-r13` and `lince-interface-fast-r13-audit` (heap-audit), clean snapshots of
6b139576 (P-62–P-64 with render's DR-79); window0 1920 × 1052 at 60 Hz, in its scope at nice 5,
under the lock with the build cap, the watcher armed; 3 runs each, interleaved; medians (range);
package 79–91 °C. `target/next-runs/r13-mem/summary.txt`.

- **The trim's final rules confirmed** (P-58; `trim` against `--no-trim`, the rest sample now 10 s
  after start, after the start-up trim, P-64). RSS MiB, rest / 3 s after leaving the workspace /
  3 s after coming back:

  | session | trim | no trim |
  | --- | --- | --- |
  | cards | 214.9 / 215.7 / 216.8 | 228.4 / 229.5 / 230.2 |
  | pictures (100 landed) | 235.5 / 229.6 / 245.7 | 257.2 / 258.3 / 261.7 |
  | one vkcube window | 217.2 / 217.7 / 219.0 | 232.5 / 233.4 / 234.2 |

  Two trims a run, at 8.5 s (start-up) and 12.6 s (2.3 s after the switch away), 1.7–2.5 ms each
  (0.6–6.9) on the `trim` thread, returning 6–15 MiB (0.6–32); a trim asked for at the end then
  returns 0.8–6.4 MiB (no trim: 17–22). Every switch's first frame on time (0 late of 6 in every
  variant); the switch-back phases 0 late with the trim (pictures without it: 1 late of 15 in one
  run). Coming back to the pictures rebuilds them (+10 MiB until the next release's trim).
- **DR-79 (`ANV_DEBUG=no-slab`) against the driver's defaults (`ANV_DEBUG=`), GPU memory at rest**
  (fdinfo of the process's DRM clients): DRM total 66.8 against 86.1 MiB (cards), 104.9 against
  116.2 (pictures), 74.0 against 93.3 (vkcube); resident 64.5 / 84.0, 102.6 / 114.1, 71.7 / 91.2.
  The Stage's own ledger is the same (15.5, 53.5, 22.7 MiB): the 11–19 MiB are the driver's slabs.
  RSS unchanged (215.1 / 234.9 / 217.5 MiB with slabs): on this integrated GPU the slabs are
  system memory outside the process's resident set, so DR-79 frees ~19 MiB of RAM the RSS never
  showed.
- **Threads at rest: 55** (cards; `memory.audits.rest.status.threads_by_name`): the backend's ~25
  (`iroh-blob-store` ×8, `fiote-recognition` ×4, `fiote-speech-0…3`, `sqlx-sqlite-worker` ×4,
  `backend` ×3, `lince-edit-journal`, `blocking-1`, `async-io`), Mesa's 5 (`disk$0…3`, one more
  than round 9, and `traceq0`), the frontend's and the Program's 24 (Stage, present, raster,
  Dynamics, Content with 2 decoders and 2 job workers, 2 AccessKit, the journal's 3, castles,
  file-grants, lessons, picker-folders, trim, watchdog, winit's `pump_events`, main) and the
  measuring `rest-watch`.

- **The C heap by thread** (P-64; `lince-interface-fast-r13-audit`, `target/next-runs/r13-audit`,
  `heaps-end.txt` after the end's trim, `heaps-rest.txt` at rest; 3 runs a session, MiB of "C +
  free" = a heap's resident memory less the Rust bytes in it). Cards: the allocator 108 in use, the
  live Rust heap 32. **The Stage thread's arena 31.7** (35.1 resident, 3.4 Rust): the GPU driver's
  allocations. **The arenas SQLite's worker threads used first, ~30.5** (two heaps 21.4, one 9.1;
  `sqlx-sqlite-worker`, then `backend-open` and `backend`, whose Rust bytes there are 0.2).
  **An arena the Stage's pipeline threads used first and SQLite's after, ~10.8** (`prep`,
  `prep-late`, then `sqlx-sqlite-worker`): the driver's compile leftovers or SQLite, not told apart
  (arenas pass to the next new thread). The Cell runtime's own arena 6.5–7.2 of C (17 resident, 10.2
  Rust). Everything else under 3 together. **The speech engine holds nothing at rest**: the eight
  `fiote-speech-*` and `fiote-recognition` arenas are 0.0 resident in cards and vkcube (in pictures
  the backend's threads reuse them: 0.3–1.1); only its 8 threads (stacks) cost. Blocks mapped on
  their own: 11.0, 9.3 of them Rust. Pictures: SQLite-first arenas 27.6 + 10.9, the Stage's 31.5,
  Content's decoders 5.1; vkcube as cards.

Earlier, m2 (24 November, stand-in layout): first frame 515 ms, local echo p95 18.3 ms, H3 pan
GPU p50 3.4 ms, H1 GPU p50 5.0 ms. Gate figures still need the optimised backend
(`--profile fast`).

### Round 12 (28 November)

- **The suite ran for the first time since round 10**, in the shared directory, plain profile:
  first 213 passed, 7 failed, 5 ignored on the tree before this round's work (four tests of the
  Program's were wrong about today's data, one waited too short under load, one was Life's and
  one shell's); at the round's end **238 passed, 0 failed, 5 ignored** of 243, with `children`
  and `driver_env`, on the tree with every commit below (load average 3 to 4, the unit tests in
  30 s). The 5 ignored are measurements. Two end-to-end tests of `programs::tests` were
  intermittent on the way (the test client's `get_data_device` was not flushed before a drag or
  a paste); shell found and fixed them.
- **Why every build recompiled the engine** (found and fixed under `main`'s one-off, 104ea393):
  lingua's build script kept the calling shell's whole environment in the stamp of its compiled
  parser, so every `cargo` call rebuilt the parser and every crate above lingua. A snapshot check
  of lince-interface with nothing changed went from 8 min 2 s to 1.3 to 1.5 s. Details in
  `crates/transport/HANDOFF.md`, item 7 of the approved backend fixes.
- **Tests build with the plain profile** (`build-measure.sh test`, `check`, `clippy`): the
  frame-path optimisation overrides are for `build` only. With them a test build made its own
  copy of every crate in the directory all workstreams share and held its lock for an hour.
  `LINCE_TEST_OPT=1` brings the overrides back for a test that needs the frame path fast.
- **Built:** the restore of what a component's event placed (P-78), F5's editor (P-78), the notices,
  undo's Show and the palette's undo names (P-79), the relation Area's and its members' flags
  (P-80), the lesson engine's second slice (P-81), the session and the Park package (P-82),
  custom Castles' 3D records (P-83), the Program's commands by key (P-84), F5's albedo rule
  (P-85).
- **Under `main`'s one-off, in others' crates:** lingua's build script (104ea393); the transient
  notice's action and polite region in `lince-workspace` (d83d76d1, its whole suite green: 89
  passed, 1 ignored); `WorldSync::material_slot` and `Stage::world_material` with the albedo
  rule.
- **`lince-component-hosts`:** the calls' shapes are type aliases (6c0353be): clippy's
  `type_complexity` reported six keys. A key with a new shape names it the same way.
- **Elements' switcher rows** say where an entry is: the workspace model sets
  `Model::workspace_names` (Stage workspace → name) wherever it sets `workspaces`. A workspace
  restored from the trash gets its Stage workspace a moment later, so its name joins at the next
  change of the list.
- **Commits of round 12:** 104ea393 (lingua), 6c0353be (lince-component-hosts), d83d76d1 (the notice, in
  lince-workspace), 775c1f8e (the suite's five tests), 86e15dc1 (the restore), e05b079e (F5's
  editor), ef7acd37 (notices, undo's Show, the palette's names), e0f7f624 (the relation flags),
  957d931e (the lesson slice), c10aee65 (the session), 691baf30 (the Park package), 2b2f6c8f
  (Castles' 3D records), 37a25457 (commands by key), ad463e54 (the albedo rule), and this
  hand-off's commit (the workspace names, the test profile, DECISIONS P-78 to P-85). Each
  checked on its own tree in the Program's snapshot (07 §4) before it went in.

### Round 13 (28 November; the owner's wrap-up: code only, nothing run)

The owner's order for this round changed three times and ended as: wrap up quickly, **do not
test or measure**, fix only faults and stand-ins in what lince-interface already delivers. So every
line below was checked with `cargo check --tests` only: lince-interface and the wire on the shared
tree, and the wire again on a clean snapshot of the commit. For lince-interface's part of the
commit, every name its hunks use was read against `HEAD` instead (the lesser check of 07 §4):
a snapshot check of lince-interface starts from nothing and checks the whole backend.
**No test was run, on any host; nothing was measured.**

- **The Program's command range is the wire's** (P-86): `lince_wire::screen::command::PROGRAM`
  to `PROGRAM_END`, `program(index)` and `program_index(command)`, added to `crates/wire` under
  `main`'s one-off (shell had ended its round). `commands::PROGRAM_BASE` is gone. The value is
  the stand-in's (0x0002_0000), and nothing saved names these ids, so nothing changes at run
  time.
- **Every command of shell's that a user runs has a palette row and a name** (P-86): tabs
  (the product's `item.group-*` ids, and two new rows for joining the tile on the left or
  right), scratch items (the product's four `item.scratch-*` ids on the Stage's two
  commands), the switcher (`focus.recent`, `focus.recent-previous`: Alt+Tab and
  Alt+Shift+Tab by default) and `workspace.back`. The table has 149 commands.
- **Faults fixed in delivered behaviour** (P-86):
  - A chord with `Shift+Tab` never reached its command: the keymap delivers `ISO_Left_Tab`,
    which the Program's key table did not list. The hardware keys (the XF86 block) were
    missing the same way.
  - The Stage's own extra chords (Ctrl+Y for Redo, the logo key with Tab for the switcher)
    stayed bound when the user unbound or changed the command in the shortcut editor. They
    now go with the command's default combination.
  - A workspace restored from the trash had no name in the switcher's rows until the list
    next changed. It is named as soon as the Stage has placed it.
- **Untested**, in order of risk: the switcher from Alt+Tab end to end (its session, the
  list, the release of Alt); the tab and scratch commands run from the palette (the palette
  has the keyboard when a command runs: the Stage must act on the item that had it before,
  as it does for maximise); the unbinding of the Stage's extra chords at start; the
  restored workspace's name. The tests of `commands::tests` and the wire's new test state
  what is expected and have never run.
- **Dropped by the owner, parked with their design:** `window --drive FILE`, its drive files
  and the gate table ("Next steps" 0). Nothing of them is in the tree.

### Round 14 (28 November; the port to completion: code and `cargo check` only)

**Nothing was run: no test, no measurement, lince-interface never started.** Every line was checked
with `cargo check --bins --tests` of lince-interface from a clean snapshot of `HEAD` with the round's
hunks (`program-r11/snap-check.sh` in the session's temporary directory; the shared tree never
compiled lince-interface that afternoon, other workstreams being mid-edit), and `--tests` of
`lince-boards` and `lince-component-hosts` on the shared tree.

- **Events a component emits that nothing heard** (P-87, `src/carry.rs`): Karma's firmware setup
  ("choose-folder" opens the file picker's folder mode and answers "folder-chosen" with the
  granted folder's path; "open-file" with a path opens the file in the code editor through that
  folder's grant), "open-signal-video" and "open-simulation" (a line: neither castle is
  built yet), "query-run" for Boards' assertion view (it takes the query and saves it), and
  "file-moved" passed on as `lince_component_hosts::SOURCE_MOVED`. "trust-open" was already heard
  (`trust.rs`).
- **The lesson engine** names Life's operations (`lesson::performs`): saving and pausing a rule,
  saving a Frequency, starting and stopping the stopwatch. A step waits for the stopwatch's two;
  the three that write Records are named and not waited for until a lesson has its sample Cell.
- **A sound cue's key** (`lince_component_hosts::SoundCue`, `Cue`): `SoundCue::play(w, &cue)` is
  silent until the media components install the output (`w.set_ext(Rc::new(SoundCue(..)))` calling
  `Mixer::play`). Nothing asks for a cue yet (the Time Castle's blip, an Area's sound).
- **The desktop's settings** (P-88, `src/desktop.rs`): `<data>/park.json` read at start — the
  session programs, the external commands with their rules, the pointer settings. In a desktop
  session the table's commands start them ("launch.terminal", "launch.launcher", "session.lock",
  "launch.editor", brightness, volume, mute, media keys, the two captures); the pointer settings
  go to the displays' input configuration; the start-up program runs when the session starts.
- **Not done, with what each needs:**
  - **A held brightness or volume key does not repeat** (`desktop::Action::repeats` is the
    rule, unused): the Stage sends a bound chord's command once per press. Shell's: repeat a
    held chord for the commands the Program marks. So `crates/host/src/external.rs` is not
    ticked.
  - **The locked rule has no input**: `Desktop::locked` is never set, because the Program does
    not hear the Compositor's session lock. Until it does, every command runs as unlocked.
  - **A screenshot command's capture access**: the built-in command (Grim, Slurp, wl-copy) is
    started as an ordinary client; if the Compositor gives screen capture only to a client it
    was told to trust, the Program must start it that way (`Description::capabilities` says
    which command may ask).
  - **No editor for these settings** (Elements' Customization, chunk 5c), and nothing writes
    `park.json`; its `outputs`, `keyboard` and `devices` are not read (chunk 5c,
    `crates/park/src/commands.rs`). "hardware.display-off" and "-on" have no table row.
  - **The canvas background** (`canvas_background.rs`, chunk 5b): not started. The Stage keeps
    a `shell::Background` per workspace (spacing, thickness, two colours) and has no way to set
    it: `Stage::shell()` is read-only. It needs one method of shell's, for example
    `Stage::set_background(workspace, Background)` that sets the field and calls
    `damage_workspace`; then the Program reads a workspace's saved colours and grid at load and
    sets them through a `Job` of `adding.rs`. The pattern's strength (the old `CanvasPattern`
    token) is not in `Background`: that part needs the grid's shader.
  - **The trust buttons of other components** (`crates/trust/HANDOFF.md`, step 2): none of
    them sat in Boards or the workspace components. They were in the Record card's rows and the
    Record view (Records'), the Organ Castle and the Transfer Castle (not ported yet). Each
    emits `lince_trust::OPEN` with `Opening::to_text()`; the listener exists.
  - **The Protein Castle's editor opened on an assertion view starts from a new Protein**, not
    the view's: `records::edit_query` reads `protein::owner_query`, which finds only Proteins of
    a subscription the owner owns. Records' side: read the view's query
    (`boards.assertion_view(..).query`) when the owner is an assertion view.
  - **A plain code editor does not follow a moved file** (`store::EDITOR_SOURCE`): only the
    event is offered (`SOURCE_MOVED`); the IDE's hand-off has the line.
  - **A firmware folder's grant is not kept across restarts**: after a restart "Edit firmware"
    asks for the folder again.
  - **The drive file of the owner's Protein case** (queue item C): not written. `window --drive`
    does not exist ("Next steps" 0 has its design).

### Round 15 (28 November; the port to completion: code only)

**Nothing was compiled or run.** The owner's order during the round: code only, no `cargo` at
all; main makes one compile pass at the end. Every line was written against the code it calls,
read first. Expect small compile errors in this round's hunks; each decision is in
`DECISIONS.md` (P-89 on).

- **The canvas background** (P-89, `src/background.rs`; stage DS-119): the theme's and each
  workspace's background and grid colours, grid spacing and thickness, as scene settings, shown
  from the first frame. The canvas colours editor calls one function:
  `background::set(w, None | Some(workspace), Canvas)`. The pattern's strength is render's
  (one field of `shell::Background`, one line of `compose.rs`).
- **A held brightness or volume key repeats** (stage DS-118, `commands::repeating`).
- **The locked rule hears the session lock** (`desktop::lock_flag`, `Adder::locked`,
  `Programs::locked`). The glue never answers `Event::LockRequested`, so a locker is never
  told the session is locked: the Compositor's.
- **The Protein Castle's editor opened on an assertion view starts from the view's Protein**
  (`Boards::assertion_query`, `records::edit_query`).
- **Opening rules** (P-90; `src/opening.rs`, `programs/opening.rs`, `adapter/opening.rs`): the
  rule Records in the order of `interface.lingua`'s `opening_rules`, decided by the glue for a
  new window (workspace, output, size, floating, maximised) and again by "Reapply opening
  rules". Not done: a window's own overrides, the rule's `focus`, the list and the editor
  (5d; `opening::rows`, `set_order`, `save` wait for them).
- **A window's saved profile** (P-91; `programs/profile.rs`): a window shown without a saved
  placement gets one, given back when it closes; its Record is one across runs (the placement's
  id as its identity) and its header shows the app id. Not kept: theme overrides, capture
  exclusion, the command that starts it again.
- **A Terminal from the store** (P-92; `src/terminal.rs`): saved and restored, its own shell
  session, the user's shell; removing it ends the shell.
- **Park's settings file at start** (`desktop::with_park_input`): `park.json`'s `keyboard` and
  `devices` where `interface.lingua` names none. Dropped with the reason (DECISIONS, P-88): an
  output's mode, refresh, rotation, colour mode and "disabled". **Hardware keys** (brightness,
  volume, media, Print) pass keyboard focus to their commands (stage DS-118).
- **"Window properties"** also opens the Record a selected item shows
  (`records::window_properties`); an item with no Record is the Item properties panel's
  (elements', chunk 5d).
- **Symbol fallback faces** (P-93): Noto Sans Symbols 2 and DejaVu Sans, faces 5 and 6, named
  as Parley's fallbacks in `crates/content/src/text/mod.rs` (one const, one loop: Content's
  file). **Not done: the CJK face** — the font database is fixed at start; a face added while
  running needs Content's `TextSys` and render's raster worker to take one (`theme/cjk.rs`
  stays unticked).

- **Commits of round 15:** d978cd9a (the canvas background, the held keys, the lock, the
  assertion view's query), 1def4660 (opening rules), 3fe8c0ec (a window's saved profile),
  the Terminal's commit, the fonts' and "Window properties", Park's file and the hardware
  keys, and this hand-off. Additive hunks in `crates/stage` (DS-118, DS-119, two helpers: its
  HANDOFF, "From the Program, round 15"), `crates/boards/src/lib.rs` and
  `crates/content/src/text/mod.rs`.
- **Not done, with what each needs:**
  - **The tray** (`tray.rs`, unticked): the icon ("Show Lince", "Quit Lince"), closing the
    window to the tray, a second launch showing the running one. Nothing was written. What
    it needs first is the nested host's: hiding and showing its window (winit cannot hide a
    Wayland window; the old interface destroyed and re-made it, which here is the swapchain:
    GPU-path code), and a close that reaches the Program — `HostEvent::Close` only sets
    `StageStatus::close_requested`, which nothing in lince-interface reads. Then the Program's part
    is small: the old tray's service as it is (`ksni` `=0.3.7`, `async-io`, already in
    `Cargo.lock` through the old interface; a thread of its own that sleeps in D-Bus), "Quit"
    as the session's end (`session_end`), and the single-instance lock and socket of
    the old crate's `crates/interface/src/activation.rs` (engine-free: `claim`, `InstanceEvents::take_show`).
  - **The CJK face** (`theme/cjk.rs`): built later that night, see "The CJK face on first
    need" below.
  - **The opening rules' list and editor** (chunk 5d, eight files): not started.
    `crates/desktop-settings` exists and its agent was still at work. The Program's side is
    ready: `opening::rows` (the listed rules in order and the unlisted ones), `set_order`
    (after the list saved `opening_rules` in `interface.lingua`) and `save` (a rule at its
    next revision). A new rule is a plain Record (`create-record`) and then `save`.
  - **Opening rules:** a window's own overrides, the rule's `focus` (P-90).
  - **A window's profile:** theme overrides, capture exclusion, the command that starts it
    again (P-91).
  - **The session lock is never answered** (`Event::LockRequested`, `confirm_lock`): the
    Compositor's glue shows no lock surface, so a locker waits; the locked rule itself works
    from the moment a locker asks.
  - **Everything of this round is uncompiled.** Likely places for a first error: the closures
    over `self` in `adding.rs`'s `Job::Create` arm (`self.paint` inside the `then` closure),
    `programs/opening.rs` (`reapply_opening`'s borrows of `self.windows`), and the wire and
    Stage calls named from memory of one reading (`Stage::workspace_camera`,
    `Stage::selected_windows`, `Collection::append_fallbacks`).

### The hosts' port (28 November evening; code only, never compiled or run)

The lines of `port-chunks.md` about the hosts, the tray and a font, by one agent. Nothing was
compiled or run; expect small compile errors in these hunks.

- **The tray, the window closed to it, one Lince per data directory** (`src/tray.rs`; stage
  DS-124). A run the user drives in a window of its own (`--host nested`, no script, no
  record, not driven, not back to back) claims its data directory before anything of it is
  opened: a second launch asks the first to show its window and ends (the lock and socket of
  the old interface, same names and request, std only). Once the Stage runs, the tray's thread
  starts (`ksni` `=0.3.7` on a one-thread tokio runtime of its own, asleep in the bus).
  - The decision is `tray::Window`, on the Stage thread in the Program's extension
    (`adding.rs`: `Job::Window`, `Adder::window`, `Ext::window`, and one swap a turn in
    `file_gestures`): a close while the tray shows the icon hides the window
    (`Stage::set_host_shown`), "Show Lince" or a second launch brings it back with the
    desktop's activation token, "Quit Lince" and any close without a tray end the main
    thread's wait.
  - **In every other run a close now ends the run** (the hold or the session): the nested
    window closed during a measured run, and Ctrl+Alt+Backspace on the displays, which only
    printed a line before.
  - **A normal start asks the parent to minimise the window**; on a parent without minimised
    windows (niri) the window stays where it is and Lince keeps running. Really hiding it is
    behind `LINCE_UNVALIDATED_GPU=1` (`window-unmap`, the Stage's hand-off).
  - Differs from the old interface: a tray that leaves while the window is hidden brings the
    window back instead of ending Lince; there is no setting for "close minimises".
  - `--session --host drm` claims nothing: its start is not changed.
  - Likely first errors: `ksni`'s `StandardItem::activate` closure type, `File::try_lock`'s
    error type, the `async-io` and `tokio` features of `zbus` together (as in the old
    interface, which spawned the tray from a tokio task the same way).
- **Capture exclusion and the lock** (`crates/park/src/presentation/capture.rs`): nothing to
  write. Items and windows are left out of capture until allowed (`CAPTURE_OK`, the page
  "External capture and sharing" of `media/capture.rs`), and the Compositor stops every
  capture while the session locks (`crates/compositor/src/capture.rs`). Ticked as present.
- **Display magnification** (stage DS-125, host-drm H-27; `desktop_settings.rs`). The saved
  factor (`park.json`, `outputs.<name>.magnification`) is shown at start
  (`magnifications`, `magnify_at_start`, called from `window.rs` once the Stage runs) and at
  once when the display editor saves (`Write::Display`: written first, then
  `StageSide::magnify`; a refusal is the section's status line). The table's three commands
  (`accessibility.magnification-increase`, `-decrease`, `-reset`) run in a desktop session
  (`magnification_command`, from `workspace.rs`): one step on the display the pointer is on,
  then saved off the Stage thread. On a window host every one of them answers that the host
  cannot magnify.
- **A display's mode, tried and kept** (stage DS-126, host-drm H-28; `desktop_settings.rs`
  `mode_asked`, `StageSide::modes`, `try_mode`, `keep_mode`, `revert_mode`; the editor's row
  in `crates/desktop-settings/src/displays.rs`, `model::ModeAsk`, `model::parse_mode`). The
  Program only passes the request on and says the answer in the Displays section's status
  line; the deadline is the Stage's. No mode is written to any file or given to a host at
  start. Left unticked (`crates/host/src/display.rs`, `layout/desktop/monitors.rs`):
  Identify, rotation, colour mode, a display turned off, an arrangement tried at once, and
  position, scale and adaptive sync applied while running.
- **The displays together** (stage DS-133, host-drm H-29; the displays' port, 28 November
  late evening; code only, never compiled or run). `desktop_settings/arrangement.rs` (new):
  `model::DisplayAction` — Identify, Test, Preview, Keep, Revert — passed to the Stage thread
  (`StageSide::identified`, `arrangement`, `keep_arrangement`, `revert_arrangement`) and
  answered in the Displays section's status line. The deadline is the Stage's; this module
  holds no timer. "Keep arrangement" saves each display's scale, place and adaptive sync
  (`put_choices`, one test) from what was previewed (`Installed::previewed`); **a mode, a
  display turned off and a turn are never written to a file or given to a host at start —
  do not add a path that saves one.** A display's "Save" now also gives the host its scale,
  place and adaptive sync while it runs (`Write::Display` carries the choice,
  `StageSide::place`); a window host changes no display and the choice waits for the desktop
  session. `crates/host/src/display.rs` is ticked; `monitors.rs` stays unticked for quarter
  turns and the colour mode, which no host carries.
- **The CJK face on first need** (`crates/mobile-presentation/src/theme/cjk.rs`, ticked; 28 November
  night, code only, never compiled or run). No GPU path is new: a face is data to the glyph
  raster path that exists, so nothing is behind the gate.
  1. **The database** (`crates/wire/src/fonts.rs`): `FontDb` has one late slot, an
     `Arc<OnceLock<Face>>` shared by every clone. Its id is `FontDb::late_id()` (the one after
     the start's faces: 8 in `window::font_db`), `FontDb::set_late` sets it once from any
     thread, `FontDb::face(id)` answers it with no lock. The same file holds what the face is
     for: `is_late_char`, `needs_late_face` (text with no byte ≥ 0xE1 returns after one pass)
     and `LATE_SCRIPTS`.
  2. **Content** (`crates/content/src/text/late.rs`, `crates/content/src/late_face.rs`): a word
     shaped for the first time, a Parley paragraph and a field's paragraph each test their
     text once while a loader waits (`TextSys::note_late`); `Content::turn` ends with
     `World::late_face_poll`, which runs the loader as a job (a worker in the real loop) and
     sets the slot there; the job's answer calls `World::late_face_arrived`:
     `TextSys::take_late_face` registers the family with Parley as the fallback of its
     scripts and drops the words and cells shaped without it, then the labels, code lines,
     fields, Summary titles and terminal cells that hold such characters are laid out and
     drawn again in place (nothing is rebuilt; a composition in a field goes on).
  3. **The Stage** (`crates/stage/src/text/shape.rs`, `titles.rs`): the raster worker reads
     faces through `FontDb::face`, so glyphs of the late face raster as any other; its title
     shaper takes the face too (`Shaper::take_late`) and shapes titles holding such
     characters again when they are next asked for.
  4. **The Program** (`src/cjk.rs`, one line in `window.rs`): the loader reads the file from
     `LINCE_CJK_FONT`, else `share/lince/fonts/NotoSansMonoCJK/NotoSansMonoCJKjp-Regular.otf`
     beside the program's `bin/`, else the repository's `institute/assets/fonts/`. It is not
     in the program's bytes. `licences.rs` lists the face.
  - **Left:** (a) **the package does not install the file yet**: `flake.nix` needs one line
    installing `institute/assets/fonts/NotoSansMonoCJK/NotoSansMonoCJKjp-Regular.otf` to
    `$out/share/lince/fonts/NotoSansMonoCJK/` (the root files are the coordinator's); until
    then a packaged build says on standard error that the face was not loaded and shows
    boxes. (b) The Stage's stand-in titles (dormant cards, `stage/titles.rs`) that were shaped
    before the face came keep their boxes until Content builds the item: the Stage is not
    told that the face came. A canvas that shows such text in stand-ins only never asks for
    the face (only Content's layout does). (c) When this first runs, check a field in the
    middle of an input-method composition when the face lands, and a terminal printing CJK.

## Uncommitted or half-done

- Round 15: nothing of the Program's is uncommitted at the round's end.
- Round 14: nothing of the Program's is uncommitted at the round's end.
- Round 13: nothing of the Program's is uncommitted at the round's end.
- Round 12: nothing of the Program's is uncommitted at the round's end. Not done:
  - **The ThinLTO comparison** (queue item 7, "Next steps" 1): the machine never had room. Every
    workstream was building all night, and an optimised build of lince-interface beside them would
    have taken the shared directory's lock for an hour.
  - **A run of `--session`**: it takes the displays, so it is never run on this machine while the
    owner's desktop is live. Its parts are tested; the whole is not.
  - **The Park package is evaluated, not built** (P-82).
  - **The albedo rule and Castles' 3D records are not checked on a GPU** (the 3D workstream is
    paused); their tests are on the null Stage and at the scene's level.
- Round 11 (in progress): the boards wiring (P-69), the saved view state and the component crates'
  table, Overview after a move (P-70), Boards' round-3 field ids and uid lists, render's run
  record line (2ee940db), the threads' drafts (P-72), the journal's undo receipts (P-71, undo's
  part 2), the component hosts (P-74), Todo and Kanban (P-75), F5's Content side and undo's part 3
  (P-73, P-71), runs (P-76), shell's C2 at load and its commands (P-77), components' generic
  save hook (`editor::SAVE_DOCUMENT`, main's one-off). Next: F5's editor (queue item 3, its plan
  approved), then the queue below.
  - **Commits of round 11:** 795163f9, 24a79fb4, f05e6732, c4416a06, 1f3aae70 (F5's Content side,
    undo part 3), c47d2f95 (runs), fbd6451b (C2), 4303759f (fbd6451b had taken another
    workstream's native-paste hunks in `programs.rs`: put back), e2fa2cdb (components' save hook,
    main's one-off; its 11 editor tests pass). All re-checked or checked from clean snapshots
    (07 §4).
  - **Not run yet:** lince-interface's full test suite on this round's commits. The test build was
    stopped for disk (27 November, 40 GB free). Run it in `target/next-program` when the tree is
    quiet and list the uncommitted hunks it carried. The new tests: `effects::tests`,
    `undo::tests`, `undo::content_tests`, `adapter::runs::tests`, `commands::tests`,
    `elements::tests`, `component_settings::tests`.
  - **Snapshot checks** (`/home/user/.claude/jobs/c9fcd6a7/tmp/program-r11/snap-check.sh`):
    `cargo check` only, in `target/next-program-snap`, refreshed with `rsync --checksum`. A shared
    file goes in as `path=<file with only my hunks>`. Commit a shared file through a private
    index built from that file, never `--only` on a whole file others may be editing.
  - Life adds its `runs::RUNNERS` line and removes runs.rs's two `allow(dead_code)` lines (agreed
    with Life).
- Round 10: committed — 849ece69 (P-62, `overview_spaces`), 6b139576 (P-63 DR-79 and the
  terminal one-off, P-64 the audit's rest sample and heap pairs), and the round's last commit (P-65
  `set_on_created`, the figures, this hand-off). Measured: the trim, DR-79 and the C heap split
  (above). **Building when the round ended:** `release-thin-r13`, the release profile with ThinLTO
  (a clean snapshot of 6b139576; log in the session's temporary directory,
  `program-r10/build-thin.log`): when `target/next-runs/bin/lince-interface-release-thin-r13` exists,
  do next step 1. **Tests not run this round** (the shared tree's debug builds crawled under
  others' work; every check passed `--all-targets`, default and `heap-audit`): the heap-audit
  unit tests (`build-measure.sh test --bin lince-interface --features heap-audit -- heap_audit::`;
  the pairs follow a block into a mapped one and out when freed), and, if the round's last run
  did not finish (`program-r10/tests-final.log`), `grants::`, `overview::`,
  `the_stages_driver_variables` and `--test driver_env`. The overview and driver_env tests passed
  before their commit.
- Round 9: everything is committed — 704e0434 (the audit and the trim), 41ce7d86 (resident code,
  SQLite's count, the Stage's cache directory), d8051e87 (J-25), 3b835662 (P-59, P-60, P-61, the
  trim's final rules), 8423e7ea (arenas; P-57, P-58), ee9bac7c (jemalloc's figures). fast-r12 (a clean snapshot of
  8423e7ea) was building when the round ended: `target/next-runs/bin/lince-interface-fast-r12` with its
  tree file once done (`build-r12.log` in the session's temporary directory). Not measured yet:
  fast-r12 (the trim at 8 s and the
  delayed checks) against `--no-trim` — see "Next steps" 1. lince-interface tests: the round's new ones pass (14); the whole suite was not rerun.
- Round 8: everything is committed with its tests (7f7b4ba7 in `crates/practice`, 3430e993,
  236f1055 and the hand-off): lince-interface 129 pass (4 ignored). The `--switch` measurement's
  figures are under "Round 8" when measured; not reached this round: see the next steps 1–3.
- Round 7: the desktop basics (P-45), Overview's items (P-46), the World of a spatial workspace
  (P-47), the panel's `placed` (P-48) and the licences (P-49) are committed with their tests.
- Round 6: workspace switching (P-44), the park-mode timeline and trace (9c5f308e) and the 3D
  records (J-24) are committed with their tests (see the state table).
- Measured: the park-mode table on fast-r6 (round 6). Not yet: the debug-backend workload runs
  (next step 2).
- Clippy of lince-interface does not run now: `cargo clippy` replaces the compiler wrapper, and the
  engine's file-sync future needs `-Zhigher-ranked-assumptions` (the wrapper's flag). lince-interface
  builds with warnings denied and none appear.
- Removing an element: the Program carries out the deletion dialog's `DeleteItems` at the end
  of each Content turn as `World::remove` (`elements::carry_out`, closing a removed terminal's
  session); the Stage saves the removal (DS-36).

## Areas the user draws (28 November; code only, never run)

The Areas workstream's round: Areas of influence the user draws, across `lince-wire`, the Stage's
card code, `lince-workspace` and the Program. **Nothing was run**: `cargo check --tests` of
`lince-wire`, `lince-stage`, `lince-workspace` and `cargo check --bins --tests` of
`lince-interface` only. The tests beside the code were written and never run. Parity: AR in
`crates/workspace/PARITY.md`.

**How an Area is built**
- **An ordinary element.** A drawn Area is a placement whose content is `Content::Area`, with its
  Area record (shape, reach, depth, on or off) and its behaviour in settings it owns: `area.drawn`
  (the mark), `area.name`, `area.force`, `area.target`, `area.sort`, `area.scale`,
  `area.immunity`, `area.filter` (`src/areas.rs`, `from_saved`, `settings_of`, `record_of`). The
  Stage moves, resizes, selects and deletes it like any item, and saves that itself.
- **Added and restored** through the additions' path: `areas::Program::create` builds the
  `NewItem` and calls `store::add`; `store::restorable` takes Areas marked `area.drawn` beside the
  Protein Areas; `store::declare_in` hands them to `areas::declare`; `store::forget` drops them.
- **Declared** (`areas::declare`, once per item, under the item's kept scope): the components' builder
  (`lince_workspace::areas::view::area`), then three effects — the filter's query
  (`hold_query`, keys only), what the Stage gets (`World::areas` with `AreaDef::drawn`, sent again
  when the settings, the item's size or the matches change), and the Area record
  (`SceneOp::SetArea` through `Adder::record`, no undo step). Settings are saved by
  `saving::watch`.
- **To the physics thread:** `lince_wire::DrawnArea` rides in `AreaDef::drawn`; the Stage's
  `inner_area` (`crates/stage/src/stage/cards.rs`) applies it to the `AreaSpec` it sends, and
  keeps the Area at its item as the item moves (`owner_moved`). `lince-dynamics` is unchanged: its
  rules already took every part.
- **Drawing** (`src/area_draw.rs`): while `Areas::tool` holds a tool, one element covers the
  output (layer `CORNER − 1`) as a value region; on release the Area is asked for as an offset
  from the view's centre, screen px divided by the zoom `Areas` hears from the shell.
- **The tab** is `lince_workspace::areas::page` (`Tab::Areas` of the edit panel); it hosts
  Records' `lince_component_hosts::RelationRules` when installed.
- `areas::install` is called in `window.rs` beside `records::install`, and lazily by `declare`:
  the other runs (`boards.rs`, `lesson.rs`, `workspace.rs` tests) get it at the first Area.

**What is left, and why**
1. **Only an owner's cards are bodies.** The Stage gives a body to the cards an owner places (a
   relation view's, a Kanban's); other canvas items have none, so a drawn Area moves, sorts and
   scales cards only. Making every canvas item a body is the Stage's and Dynamics' (collisions
   between all items, drags as `Hold`/`Release`): not a small edit. `area_effects.rs` stays
   unticked for it.
2. **The force moves nothing without a filter** (R44). The filter is a Protein query typed as
   text, or "Move every Record". Its editor (the Protein Castle on the Area) is Records'.
3. **Not built:** the Area's colour and opacity; a hole (`Content::Portal` is never placed);
   Record changes on entry and exit and creation defaults (`area_mutation*.rs`,
   `area/creation.rs`: the backend is deferred); position and size as panel fields (Content has no
   request that moves or resizes an element); drawing in a 3D workspace (the offset assumes the
   flat camera); polygon by clicks (the Drawn tool is freehand); sound. **The depth in a 3D view
   is written** (render, 28 November evening; code only, never compiled): the effect that sends
   the Area's `AreaDef` also sends `OverlayShape::Volume { item, depth }` (`World::set_overlay`)
   and the Stage draws the edges of the box below the Area's face in a 3D view
   (`crates/stage/src/stage/overlay.rs`, DR-102) — behind `LINCE_UNVALIDATED_GPU=1` until the
   overlay's lavapipe run; the old translucent fill of the volume is not built.
4. **Not checked, because nothing was run:** whether strokes beyond an element's box show (the
   reach preview's dashed line); that a value region with no thumb reports the pointer's fraction
   of its box (the drawing layer and the target handle rely on it); that `CORNER − 1` is a layer
   the Stage accepts above the canvas; a new Area's place in the stacking order (on top until the
   Stage's "send to back" exists; only its 10 px band takes the pointer).
5. An Area whose filter was cleared keeps its last query held until the Area goes (Content has no
   call that ends one query of an item).
6. **The ledger** (`.agents/port-chunks.md`). Ticked: `area.rs`, `area_input.rs`,
   `area_target.rs`, `area_drawing.rs`, `topology/area_reach.rs`, `area/editing.rs`,
   `area_effects/ui.rs`, `area_panel/maintenance.rs`. Not ticked: `area_effects.rs` (item 1),
   `area_panel.rs` (the Area's colour and the hole), `area/creation.rs` and
   `topology/area_summary.rs` (Record changes: the summary has no quantity or assignments to
   say), `topology/areas.rs` (the depth as a volume in 3D). Chunk 5c is taken by claude; its other
   files are not this round's.

**Record changes, creation defaults, the summary and the colour (28 November evening; written,
never compiled — the owner's order of no cargo).** Items 3 and 6 above are superseded for these:
- **Record changes** (`area_mutation.rs`, `area_mutation_panel.rs`; parity AR90–AR99). The model,
  the status and the panel's section are `lince_workspace::areas::changes`; they are part
  of the Area's `Spec` (`changes`, `changes_on`), saved as `area.changes.off`,
  `area.changes.enter` and `area.changes.leave`. `changes::follow`, called in `areas::declare`,
  sends the rules to the physics thread (`World::set_area_rules`, key 0, the filter's matches as
  the change filter) and keeps `Entry::standing` (enabled, or the reason not). Deciding a
  crossing stays Dynamics'. **The Cell's part is `src/adapter/areas.rs`:** `Request::Change` with
  an Assertion or a person is `PreviewAreaTransition` then `ApplyAreaTransition` (the quantity
  alone is still journaled); a refusal is the receipt's reason and stops the Area until "Resume
  Record changes". This also changes the Kanban's columns: their concepts are now asserted and
  retracted, and a concept the Organ does not have refuses the change.
- **Creation defaults** (`area/creation.rs`; AR100–AR106): `areas::creation` (`Spec::creation`;
  `area.creation.origin`, `.assertions`, `.everywhere`). Records' form asks
  `lince_component_hosts::CreationDefaults` (installed in `areas::install`) before it creates: the
  Assertions join the form's, the file origin waits in `adapter::areas::set_origin` for the
  creation of that identity (`adapter/records.rs` takes it). The Areas a form is in are the ones
  the physics thread reported it entering (`Areas::inside`): a form on the canvas is no body yet
  (item 1), so today only "Every new Record in this workspace: On" applies an Area's defaults.
- **The summary** (`topology/area_summary.rs`): the selected Area's lines name its entry and exit
  changes, whether they are enabled and its creation defaults. "Remove behavior" on a line is not
  built.
- **The colour** (`area_panel.rs`): "Area background" with its opacity (`Spec::background`,
  `area.background`). **The hole** (28 November night, a render agent; stage DR-110):
  `Spec::hole`, saved as `area.hole`; an effect of `areas::declare` sends `World::hole` with the
  workspace `workspace::before` names (the one before the Area's in the user's order) and
  declares that workspace's waiting items; `area_panel.rs` is ticked.
- **Not checked, nothing was run:** that the Stage names a drawn Area to Content
  (`UiEvent::AreaOf` for key 0 of `World::areas`), on which the rules and "Preview" → "enabled"
  depend; that a card of a Protein Area crossing a drawn Area is reported with its Record; the
  hosted draft editor inside the edit panel; a `Visual` fill given as plain `rgba`.
- **Waits on the backend:** nothing. Waits on the Stage and Dynamics: every canvas item a body
  (item 1), for a form to be inside an Area.

**How the commit was checked.** The tree of 81539b69's hunks on b40923a1 passed `cargo check`
from a clean snapshot (`lince-wire`, `lince-stage`, `lince-workspace`, `lince-interface`, with
`--bins --tests`, no warnings). By the time it was committed HEAD had moved to 8251eae6, whose
own `crates/stage/src/shell/program_asks.rs` (b1965ec7) names `command::POINTER_MOVE` and
`POINTER_RESIZE`, which were not committed yet: 81539b69 itself fails there from a clean
snapshot, in that file only, so its dependents could not be checked again at that HEAD. The
hunks in `store.rs`, `window.rs` and `main.rs` were read against the new HEAD (every name they
use exists there).

## From Insight, round 2 (28 November; code only, never run)

- `src/insight.rs` hears `open-link`, `open-resource`, `open-laboratory` and `restart-for-update`, and installs the keys `RecordSourceCard` and `SyncActivity`; `adapter/insight.rs` has the Record inspection run and the declared-control action.
- `window.rs`, four exact edits for the restart after an update (`insight::Restart`): made beside the session's end channel, heard after `insight::install`, the hold ends early on it, and after `backend.shutdown()` the new program file is started. **Never run**: see `crates/insight/HANDOFF.md`, "Known weak points".

## Build, test, measure

All cargo commands go through the shared guard (07 §4); the scripts do it.

```sh
# Inside the repository root:
nix develop .#interface -c crates/interface/scripts/build-measure.sh build          # debug backend, frame path opt-level 3
nix develop .#interface -c crates/interface/scripts/build-measure.sh test           # the plain profile all workstreams share (round 12)
#   The whole suite: `test --no-run`, then each executable it lists through tools/run-guarded.sh
#   from crates/interface, with throwaway XDG_DATA_HOME, XDG_CONFIG_HOME and XDG_CACHE_HOME, and
#   LINCE_CONTENT=<repo>/institute/trails. Keep the executables by hard link before running: the
#   next build in the shared directory replaces them.
nix develop .#interface -c crates/interface/scripts/build-measure.sh clippy --all-targets --no-deps
nix develop .#interface -c crates/interface/scripts/build-measure.sh build --profile fast   # backend optimised too (gate figures)
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-journal CARGO_BUILD_JOBS=2 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh program test -p lince-scene -p lince-journal

# Runs (inside the dev shell, for the libraries). The data directory defaults to
# ~/.local/share/lince-interface/dev and is never the owner's Lince directory.
lince-interface fixtures [--fresh-scene]
lince-interface headless --record out.json
lince-interface e2e --record out.json
crates/interface/scripts/window.sh <bin> out.json -- [--physics] [--program CMD] [--xwayland]
#   [--elements] [--terminal --compositor] [--editor] [--snapshot] [--no-script] [--seconds N]
crates/interface/scripts/measure-window.sh <bin> <out-dir>     # takes the lock, waits for quiet; 3 runs of each of $VARIANTS (default: cards h1 h1-b2b; also terminal, editor); a run with a void phase is run again (P-34)
crates/interface/scripts/check-elements.sh <bin> <out-dir>     # the default elements across three restarts, with pictures
crates/interface/scripts/programs.sh <bin> <out-dir>           # programs natively and inside lince-interface ($VARIANTS, $RUNS, $PLAY_SECONDS)
lince-interface fixtures                                       # also adds the spatial Room to a scene from before it and writes its model to <data>/assets
crates/interface/scripts/window.sh <bin> out.json -- --room --seconds 10   # the Room in 3D from the start (P-47), its frames recorded
PKG=lince-stage crates/interface/scripts/build-measure.sh test --lib --test graph_null   # another package with the same settings
# The memory audit (P-57): variants as label=binary[,window options]; one hold, 3 runs each.
crates/interface/scripts/build-snapshot.sh <rev> fast-rN-audit --profile fast --features heap-audit
EXTRA_CFLAGS=-Wno-error=int-conversion crates/interface/scripts/build-snapshot.sh <rev> fast-rN-jemalloc --profile fast --features jemalloc
nix develop .#interface -c crates/interface/scripts/memory-audit.sh <out> trim=<bin> notrim=<bin>,--no-trim
python3 crates/interface/scripts/memory-summary.py <out>          # RSS at rest / hidden / back, groups, trims
python3 crates/interface/scripts/memory-code.py <bin> <out>/*.json  # code size and resident code by crate
```

A feature build (`heap-audit`, `jemalloc`) rebuilds the backend's crates from `lingua` up in
`target/next-backend/fast` (about 30 minutes): build the variants back to back. Never run a
binary from before render's DR-74 (fast-r10 and older) without `LINCE_STAGE_PIPELINE_CACHE=off`: it
writes a pipeline cache into the owner's `~/.cache/lince`.

Keep at least 35 GB free on /home/user/git (07 §3): below 25 GB a service deletes the oldest
files of `target/` and of the owner's Lince directories.

**Launching programs: never fork.** Forking a process of about 1 GB copies its page tables under
the mmap lock (about 10 ms per GB, stalling every thread that faults meanwhile) and write-protects
every page (the Stage takes minor faults afterwards). Every launch from lince-interface uses
`std::process::Command` without `pre_exec` (posix_spawn) or `exec`: the start-up re-exec in
`main.rs` (`exec`, before any thread) and the `--program` children in `window.rs` do. Not yet:
Xwayland, started by the vendored smithay with a `pre_exec` that clears CLOEXEC on the passed
fds (`crates/vendor/smithay/src/xwayland/xserver.rs`, the Compositor's), so it forks.

**GPU safety (26 November):** `window.sh` runs lince-interface under the shared GPU hang watcher
(`tools/hang-watch.sh`: its own process group, killed at the first "GPU HANG" line of the kernel
log, exit 99) and records `"hang_watcher": "armed"` and the exit in `<out>.launch.json`;
`programs.sh`, `measure-window.sh` and `check-elements.sh` stop the batch at a 99, with a
`GPU-HANG` marker beside the records, to be reported to `main` at once. Run the batch scripts
inside the development shell (`nix develop .#interface -c …`): outside it lince-interface does not start
(libxkbcommon).

`window.sh` runs lince-interface in a scope of its own (P-29: no swap, 1 GB kept from reclaim,
CPUWeight 1000), recorded in `<out>.launch.json`; `LINCE_INTERFACE_SCOPE=0` runs it directly. The
same launch is a candidate for the product's session (the frontend's pages must not be swapped
out while idle). Our agent sessions run at nice 5, and so does the measured program; the
owner's desktop runs at 0.

## Interfaces

- **Stage** (`lince-stage`): `Stage::new`, items, views, cameras, `bind_member`, the saved
  scene's ids (`set_workspace_pid`, `set_item_pid`, `set_window_pid`) and sink
  (`set_batch_sink`), `run` or `run_with(extension)` (`programs.rs` `Programs` runs the
  Compositor); `StageCtl` for scripted input and probes (`Pointer`, `Sweep`, `Probe`, `ItemBox`,
  `Latency`: the per-input trace, DS-24); `StageStatus::dyn_awake` for time to rest.
- **Content** (`lince-content`): `Content::new(grants)`, the field catalogue, `BusEnds` (bus
  ring, requests, acknowledgements, access sink and actions), `Content::run`.
- **Components** (`lince-components`): `Components::install`, `Components::declare` (the Protein Area:
  query, graph arrangement, cards spawned `AfterPhysics`, arrows), card templates.
- **Dynamics** (`lince-dynamics`): `spawn(Config, Links::from_wire(ends))`; its worlds come
  from the Stage.
- **Compositor** (`lince-compositor`): the Wayland server inside the Stage's loop.
- **Backend**: `cell::Cell` in process, one local `transport::Session` (the adapter);
  `Backend::open_at` opens it with its threads lowered (P-28), `Backend::load` keeps it busy for
  measurements.
- **Journal and scene**: `Journal::open`, `Sender` as `BatchSink`, `Scene`, `SceneOp`.
- **Workspace components** (`lince-workspace`, the Elements workstream's): `Workspace::defaults`,
  `install`, `declare`, `model().take_ops()`; `elements.rs` is the Program's side: `seed`,
  `saved`, `place` (Stage thread), `declare` and `carry_out` (Content thread, through Content's
  `World::on_turn_end` and `World::remove`).
- **Stage status**: `StageStatus::dyn_watch` (a thread unparked when `dyn_awake` changes; the rest
  watch), `set_dyn_awake`.
- **Terminal**: `Components::sessions.set_on_open` → `adapter::terminal::start` (the Backend's).
- **Runtime placements** (P-36, `adding.rs`): `Adder::send(Request)` (from the Content thread or a
  worker) and `Adder::pids(items, then)`; the Stage side is `Ext` (the Stage's extension, wrapping
  `Programs`), `place` (also used to restore at start), `SharedSink` (the journal's sender shared by
  the Stage's sink and the extension). The Stage's `view_camera` gives the centre.
- **Store and declarations** (`store.rs`): `catalogue()` for `Model::store`, `add_item(w, kind)`,
  `add(w, items)`, `declare(w, item, &NewItem)` with the World extension `Placing`,
  `restorable(scene, ws, skip)`, `organ_drain` (the Organ's `Add`).
- **Lesson engine** (P-50, `lesson.rs`): `install(w, components, adder, Source, data, lower)` (the
  `lessons` worker), `tutorial(w, TutorialOp)` (Start and the card's commands), `trashed(w, pid)`,
  `set_up_source(root, owner)` (start-up, before any handbook load), `Handbook::load`.
  - **Instinct's hunks in `lesson.rs`** (28 November, the Instinct workstream; compiled only): the worker also reads the handbook reader's book (`instinct::read_book`) and posts it; `loaded` and `set_card` give the readers the learning progress.
  - `performs` and `confirmable` fall through to `instinct::performs` and `instinct::confirmable`: one name per operation of the 97 (`instinct::NAMES`), for the components to report (`crates/instinct/HANDOFF.md`).
- **Custom Castles** (P-37, `castles.rs`): `drain` (Content's outbox at turn end), `Worker`
  (`Job::Save`, `Add`, `Delete`, `Refresh`), `capture`, `encode`/`decode`, `instantiate`, `Library`
  (the directory and its limits), `journal_reader` (the journal's `Sender::read_scene`).
- **A component crate in the Program** (P-69; the boards first, Records and Life the same way):
  - `store::COMPONENTS`, one `ComponentKinds` line: `is_kind` (the saved scene's native kinds it builds),
    `is_default` (which of them are default elements, restored with the additions), `declare`
    (World, item, kind, title, settings, persistent id, Stage workspace → its builder and its
    view state watched), `forget` (items removed), `starting` (a new store item's settings),
    `seeded` (the workspace setting that marks its defaults seeded) and `seed_ops` (a workspace's
    defaults with that marker; the corner mark can reveal them).
  - Its store entries in `store::KINDS` (kind, name, description, size, group); its fields in
    `fields::FIELDS` (ids assigned there, each name once) and its `FIELDS` line in the test table
    of `fields::tests` (`every_component_field_has_an_id`); its installation in `window::run`'s Content
    set-up (beside `boards::install`).
  - What its items keep of their own: `saving::watch(w, item, pid, saved settings, reader)`; the
    reader gives the item's settings in a fixed key order, and what changed is saved at the end of
    each Content turn as a batch of group 0.
  - A component hosted in another component's view (Boards' assertion editor in Records' Record view) is a
    builder the Program registers with `World::set_ext`, so the hosting crate does not depend on
    the hosted one.
- **A component's adapter queries** (P-73, `adapter/computed.rs`; Boards' `boards::Board`, Sand
  packages' `packages::Resolved`, the effects' `effects::Effects` first, Records' and Life's
  next): a type implementing `computed::Query` in the component's adapter file —
  `concerns(&Event, Option<&[rows]>)` (`Event::Sync(&SyncEvent)` with `data()` and
  `projection()`, or `Event::Notices`; the newest rows for a rule on the result's members, D4),
  `rows(engine)` (a boxed future of the rows, each with `uid` and the catalogue's field names,
  computed on the Cell's runtime), `reads_notices()` — and one branch in `Adapter::request`'s
  `Subscribe` arm that parses the component's query text and calls `computed_subscribe(sub,
  Arc::new(query), &demand)`. A query about one Record resolves its uid first
  (`lock(&self.interner).uid(id)`). Field writes go through the adapter's `mutation`/`edit` path,
  typed actions through the `Request::Action` arm (a parse branch and an `async fn` in the component's
  adapter file, as an `impl super::Adapter` block).
- **The boards** (P-69, `boards.rs`): `install(w, shown)` (returns `Installed`: the `Boards`, the
  notice subscription), `declare`, `seed_ops`, `bell_pid`, `bell_of`, `note_area`, `shown`,
  `forget`; the settings of each kind (`calendar_def`/`calendar_settings`,
  `view_def`/`view_settings`, `key::*`); `local_today`.
- **Overview after a move** (P-70): `Adder::content(poster)` once Content runs; the extension posts
  `workspace::refresh_overview` after every carried-out move.

## Open questions and known issues

- The dev Cell opens in 1.3 s after a run without edits; the slow open after saved edits was
  fixed by the Backend (b9aaee4e).
- The backend wakes about 309 times a second at rest (Cell timers, periodic SQL: the Backend's).
- The corner mark lies under the toolbar it reveals (both pinned bottom-left, same layer, the
  toolbar above): once the toolbar shows, presses there reach the toolbar, so the corner mark
  can be moved only once the toolbar is off it (the Elements workstream's layout).
- The tutorial's card is a default shown always over the whole output (transparent where it has
  no region); `--snapshot` pictures show what it draws without a lesson.
- The measured terminal runs `bash --noprofile --norc` until terminals are saved placements with
  their own command (P-33).
- Clippy of lince-interface must run with `--no-deps` (dependencies' lints are other workstreams').
- The HDMI output was disconnected on 26 November: round 4's windows ran on the laptop panel
  (1366 × 740 at 60.06 Hz), not on the 1920 × 1052 window of g1, g2 and round 3's first figures.
- In edit mode the edit panel takes the keyboard when it opens (EM9). On the user's path of round
  4 (the Edit toggle, then a press on the toolbar's body) nobody held the keyboard after the press,
  so Delete reached the Stage's binding; if the panel held it, Delete would not. `main` queued for
  Elements: the panel's key handler sends Delete through `World::stage_command(DELETE_SELECTION)`
  when its focus is not in a text field. The elements check falls back to that command and says
  which path opened the dialog.

## From Stage · shell, round 10 (27 November; main queues the wiring)

- **F5 effect diagnostics for the code editor** (stage DS-83): `Stage::show_effect`,
  `set_effect_source` and `show_effect_on_material` take `report: Option<(effect, revision)>` — pass
  `Some((the effect record's id, lince_wire::source_revision(&source)))`. Each check is reported to
  Content once (`UiEvent::EffectChecked`, the device's own refusals included) and the code editor
  showing that text marks the lines, when its document key is
  `lince_components::editor::effect_doc(record id)`. `None` keeps today's behaviour.
- **Overview's drag between previews** (stage DS-81): done in round 11 (P-70). The queued
  `PREVIEW_MOVE` goes through the same check as `move_to_workspace`; every carried-out move
  refreshes Overview's items.
- **The field's move into a program, end to end** (`programs::tests::end_to_end::a_fields_text_moved_into_a_program_leaves_the_field`):
  passes and is no longer ignored. Its program never asked for a `wl_data_device`, so the drag had
  no device to enter it through; the test now makes one, as the granted-file test does.

## Next steps, in order

0. **Parked by the owner's wrap-up of 28 November** (`05-staged-plan.md`, "Wrapping up the
   performance refactor"; not taken up unless a big bug), in the order they were queued:
   - **`window --drive FILE`: the real program driven by a script**, then the owner's two
     mandatory cases (`05am`) as its first files, then the gate table on the real program.
     Round 13 designed it and read every interface it needs; none of it is built. The design:
     - **Why.** Nothing can open a board, press a chord or paste into a program in a running
       window on request: `window`'s scripts are fixed workloads, and input from outside the
       window would be input into the owner's session.
     - **Lane.** Input steps go on the Stage's control lane, as the built-in scripts do
       (`StageCtl::Pointer`, `KeyEvent` with its `mods`, `Ime` for text, `Usable` for a bar's
       rectangle), never the host's input. A real click is `Motion`, `Press`, `Release` at the
       control's centre, so the Stage's own hit test routes it.
     - **Addressing by accessible role and name.** Content's real loop keeps no name index
       (`Access::attach(false)`), so a step posts a closure to the Content thread
       (`World::poster`) that walks `World::rows.semantics`: the name is `Semantics::name`,
       else `World::text_of` (a field: its static name only); what it shows is the field's
       text, `Semantics::value`, else `text_of`. `World::region_of(node)` gives (item, inner
       slot, rectangle). Only the Stage knows where that is on the output:
       **`Stage::control_on_screen(output, item, slot, rect)` is public since shell's
       `d6c8889b`, made so for this**; call it from the Program's extension (a `Job::Locate`
       in `adding.rs`, answered on the Stage thread), with
       `stage.shell().placements.hidden(row)` for an element the Stage hides (the edit
       panel's rows live 2 s after edit mode ends).
     - **Steps:** a chord (`keys::parse`, then the key table of `commands.rs`), a click and a
       hover on a named control, text, a wait for rest (every output idle, text quiet, the
       layout at rest, no frame for 250 ms), assertions that poll until a deadline (is on the
       output, shows a text, is absent, has the keyboard, its box, one box a gap above
       another), the accessible tree as text with each node's box, the usable rectangle. A
       failing step ends the run with its file, line and reason, and a non-zero exit.
     - **Record per step:** each step's window runs to the next step's start; its frames,
       late frames and longest late run come from `phase_record` over the Stage's frame
       records, so a drive run is also a measurement.
     - **Hosts:** `--host null` (`NullHost` with `Stage::new_null`: no GPU, for the suite) and
       the GPU's headless host (`--back-to-back`, with `--hz` and `--scale` for its output);
       never the displays. A drive file names its output's size and scale itself. Always a
       dev data directory; a real-GPU run only under `tools/hang-watch.sh`, with
       `LINCE_STAGE_CACHE_DIR` set, after lavapipe with validation.
     - **The owner's Protein case cannot pass on the interface as written** (it is meant to
       run first in every suite run, the edit panel's second). Its subject, the
       Protein Area's query editor ("Add a condition", the "Condition" dropdown, "Record
       kind", "Run this query and keep results live"), is Records' Protein Castle, which has
       only a parity list and is parked. `main` put the decision to the owner: until then
       requirements `protein-laboratory` and `protein-readable-text` are not met on the new
       core and are kept by the current interface's Laboratory suite. The shared dropdown
       the editor would use exists (`lince-controls`): a combo box named after the dropdown,
       its choices buttons named by their text.
     - **The edit panel's case can run today.** Names: the corner mark is the button "Show
       controls" (pointing at it reveals the toolbar), the toggle is the button "Edit mode"
       ("Done editing" while on), the panel is the group "Edit panel". Elements' own test of
       the same rule on Content's stage double is `edit_panel_usable_bounds`.
     - **Paint checks** (`05am` §5) need a host that reads its picture back
       (`StageCtl::Snapshot`): inside the control's box, pixels with a contrast of 3 against
       the box's background.
   - **The gate table on the real program** (H1 to H3, the targets of `01` §13, the workload
     suite, start-up, memory and wake-ups at rest): not started. `fast-r13` is from
     26 November (6b139576), before rounds 11 and 12 and before shell's arrangement,
     clipboard and tiling: every figure needs a new optimised build and a new run.
   - **Drive files per component family** (`main`'s list: the boards — the bell, a thread send, a
     calendar date move —, a Record's full view and the Record Castle, the Time Castle and
     Karma's rule table, undo and redo of a move with its notice and Show, the tiling
     commands, copy and paste between a field and a program, F5's editor on a card), each
     reporting what does not work as a user would expect;
     **clippy for lince-interface** (keep the engine's compiler
     flag under clippy, so the crates above the engine can be linted); **the ThinLTO
     comparison** (step 1 below); **the stale optimised test variants in
     `target/next-backend/debug`** (left by a killed build; remove them when no build runs
     there).
   - **Left of P-86:** the product's groups from a selection (`item.group-create`,
     `item.group-add`) and its width and height steps have no command on the Stage; the
     scratch commands are toggles, so "Mark" on a scratch item unmarks it (exact commands
     need the item's state, or one-way commands from shell); the Stage's two chords for one
     command show as one in the shortcut editor.
   - **The Information tab's page** (Elements, 57cbc42d): `lince_component_hosts::InformationPage` is
     installed where the Record components are installed, once Records has built the page;
     `InspectionToggles` and `InfluenceReport` follow the same way.
   - **The lesson engine's names still missing** (P-81): Life does not yet report the stopwatch's
     Start and Stop or a rule saved or paused; it suggested "start the stopwatch", "stop the
     stopwatch", "save a rule" and "pause a rule". Then the operation-to-control table and the
     cut-out (TU13 to TU15), and the sample Cell (TU4).
   - **F5's editor, asked of Content through `main`:** an effect's editor should not take Ctrl+O
     (it opens a file over the Record's program), and a WGSL syntax set (it highlights as Rust).
   - **Notices that are reports, not answers** (a drafts file that does not read) belong in the
     notification log, not the transient notice (P-79).
   - **A model's file does not travel with a Castle** (P-83): the record does.

1. **The product's code size (round 10, queue item 4), as a ThinLTO proxy** (`main`: never a
   fat-LTO link of lince-interface on this machine while the owner's desktop is live): `build-snapshot.sh
   <rev> release-thin-<rN> --profile release --config 'profile.release.lto="thin"'` (the release
   profile otherwise as the owner's: opt-level 3, no debug info, symbols kept); then one hold with
   `memory-audit.sh <out> thin=<bin>` (SESSIONS=cards) and `memory-code.py <bin> <out>/*.json`
   beside fast's (239 MiB of functions, 80 of them duplicate copies; 69–73 MiB resident at rest).
   Label every figure "ThinLTO proxy for the release profile's fat LTO"; fat LTO's further gain
   stays unmeasured.
2. **The proposals to `main`** (queue item 5; the backend is the owner's: proposals only), with the
   round 10 figures: the speech engine's pools and model loaded on first use (or in a helper
   process) and stopped after idle; SQLite's page cache and idle connections; the ML and network
   crates behind features; fewer idle threads (55 at rest: list above); and DR-79 for the engine's
   command runner (`crates/engine/src/commands/runner.rs` spawns with `tokio::process::Command`:
   one line, `lince_stage`-free, for example a hook lince-interface sets at start that removes
   `driver_env::names()` through `command.as_std_mut()`).
3. **F5's editor** (approved by `main` in round 11; F5's Content side is committed, P-73):
   - **A store kind `effect-editor`**, its setting `effect.record` (the Record's uid) saved, so a
     saved one comes back. Its `EditorDef` has `doc: editor::effect_doc(record)`, the selected
     program's text (`effects::choose` over the effects query's rows) and WGSL syntax. Any component
     opens one for a Record through a named event (planned name `edit-effect`, payload the
     `RecordId`).
   - **Live preview at Content's turn end** (`World::on_turn_end`): when an effect doc's
     `revision` moved, its text goes through `effects::program` and is sent as
     `Change::Show { program, report: (record, source_revision(user text)) }` to every item
     showing that Record (`Installed::shown`). Use `set_effect_source` (a candidate, shown once
     ready, R33) rather than `show_effect`, which needs an extension job beside `Job::Effects`.
     The findings reach the editor through the existing `ShellEvent::EffectChecked` path.
   - **Saving**: components' generic hook (main's one-off, round 11) sends
     `editor::SAVE_DOCUMENT` from the root with `SaveDocument { key, text }` on Ctrl+S for a
     document with no file. The Program listens at the root and answers an effect doc with
     `editor::set_status("Saving…")`. It sends a typed adapter action `SaveEffect { record, rule,
     text }`, mapped in `adapter/actions.rs` to the engine's
     `Action::SetExtension { target, namespace: "lince.wgsl", fds }` with the revision current
     + 1, and shows the receipt with `editor::saved`. A refusal keeps the text and shows the
     reason. A text the check refused may be saved, but it is never applied to items.
   - Then the albedo rule (a World accessor from material id to slot; ask render and world), and
     mesh and volume effects.
4. (Done in round 11: Overview after a move between previews, P-70.)
5. **Undo** (designed and approved by `main` in round 11): the journal thread keeps the receipts
   beside its scene copy (`UndoHistory`, ≤ 16 receipts, ≤ 16 MiB, group 0 never undone, each
   receipt labelled, "Undo move of 'Kanban'"), `Sender::undo(redo)` ordered like `read_scene`; the
   extension asks it on a thread of its own and replays the applied inverse: the Stage's ops
   through shell's coming `Stage::replay` (a stand-in until then), additions and removals through
   the additions' path and `World::remove` (never a Record), a workspace move undone through
   `carry_out_workspace_move`. Conditions: per feature (a focused element with its own undo keeps
   Ctrl+Z; only an unhandled one reaches the Stage's UNDO); never destroy user data (an undone
   workspace creation is a conflict unless the workspace holds only what the group made); an undo
   touching no shown workspace applies and shows a notice with Show; redo cleared by any new user
   action; in memory for the run. Shell's part (UNDO/REDO, the request queue, `Stage::replay`, a
   removal that saves nothing, Content forwarding the unhandled keys) goes to the next shell
   agent.
6. **Saving `Components::settings`** (queue item 7): at the end of each Content turn compare each saved
   component item's `Components::settings` with what was saved and save the change as settings of its
   placement (`EDITOR_SOURCE` for an editor's picked file, through its kept grant; a Kanban's
   query; a Todo's settings), restored by `store::restorable`/`declare_in`. Todo and Kanban are not
   store kinds yet (`store::KINDS` has composition, castles, organ): add them first.
7. **Custom Castles carrying their items' 3D records** (`Scene::spatial` entries and the materials
   they name, remapped like the pids) — queue item 8.
8. **The lesson engine, next slice** (queue item 9; P-50's "not in this slice"): the
   operation-to-control table (TU13–TU15), sample objects (TU5), Perform through the features
   (TU17–TU19), the sample Cell (TU4), recalling foundations (TU8); the start's cost on a fast build.
9. The park-mode table again when `main` asks; the debug half again on a later build.
10. Later: read the owner's Park session with the park module's
   `gpu.priority` (P-66, P-67: the queue's priority, the threads' and children's nice values);
   store kinds that need more than a kind (P-33, `05u` #40); the World's rest (P-47, P-55); purging
   a workspace whose retention ends while the program runs (P-45).

## The backend adapter (`src/adapter/**`)

Owner until now: the Backend boundary workstream. Its decisions are in
[transport's DECISIONS-BUS.md](../transport/DECISIONS-BUS.md) (the adapter's are under "The
adapter round"); the backend side's hand-off is [crates/transport/HANDOFF.md](../transport/HANDOFF.md).
Terminal sessions (25 November, fd985485): `adapter::terminal::start(io, Program { cols, rows, .. })`
gives a Content terminal session its program (the user's shell on a pseudo-terminal started without
a fork, two threads, no timer); the Program calls it from Content's on-open hook. Its hand-off and
measurements are in [crates/transport/HANDOFF.md](../transport/HANDOFF.md) ("The terminal's backend side").

**Main's one-off for the Program (26 November, round 10; render's DR-79):** `adapter::terminal`'s
`Program::command` removes the variables the Stage set for its GPU driver (`ANV_DEBUG=no-slab`,
named by `crate::launch::driver_vars`) from the session's environment (`PtyCommand::env` entries
with `None`), before the session's own variables, so a terminal's programs keep the driver as the
user configured it and a variable the session sets still wins (`Program::command_without`).
Test: `the_stages_driver_variables_stay_out_of_a_sessions_program` (P-63).

**Made by the Program under main's one-off (round 11, P-73):** the computed subscriptions factored
into `computed.rs` (a `computed::Query` plug-in per component: Boards' `boards::Board`, Sand packages'
`packages::Resolved`, the effects' `effects::Effects`; Records and Life plug in the same way), and
`effects.rs`, the Records with a shader effect (recomputed only for batches that touch a
`lince.wgsl` extension or a member's quantity, D4). Boards' query computations and actions are
unchanged.

### What it is

The adapter joins Content's store and the Cell: one task on the Cell's runtime with one local
`transport::Session`, so translation happens on Cell threads, never on Content's (`02b` §5.6).
`adapter::start(handle, cell, out, interner) -> AdapterLink` starts it. Content's requests arrive
on `AdapterLink::requests`; its acknowledgements on `AdapterLink::acks`; the adapter's messages go
to a `BusOut` (Content's wire mailbox, or a `RingOut` for checks). `AdapterLink::stats` counts what
it did (`AdapterStats`).

| File | Contents |
| --- | --- |
| `mod.rs` | the task: requests, the session's answers, receipts, the run loop |
| `rows.rs` | Record uids ↔ Content's ids (`Interner`: an id is the backend's row key of the uid); JSON values as Content's |
| `translate.rs` | the backend's snapshots and deltas as Content's; Content's demand as the backend's |
| `text.rs` | titles and bodies as collaborative text: rebasing byte splices, the per-document state |
| `boards.rs` | Boards' typed queries, computed by the adapter |
| `tests.rs` | the translation against the backend's own feed |
| `live_tests.rs` | the adapter against a Cell (a temporary database with its edit journal) |

What each request becomes:

- **Subscribe**: a Protein (with an optional `"arrange"`) becomes a `Watch`; snapshots and deltas
  are checked against a replica (`nucleus::rows::Mirror`) and translated; a gap asks for `Resync`.
  A query Boards' parser reads (`lince_boards::queries::parse`) is a board query: notices,
  a Record's assertions, completions of concepts and Records (at most 12), a month of an Area
  (calendar), a Record's threads, a thread's messages. The adapter computes each on the Cell's
  runtime (off its loop), feeds the result to a `nucleus::rows::Feed` (so windows,
  acknowledgements and resynchronisation work as for watches), and computes it again on the sync
  events that may change it; the notice log wakes it through `utils::diagnostics`. The ontology's
  queries (Linguas, Concepts, AllAssertions, Terms, Definitions, History) are closed with "not
  answered yet".
- **Mutate**: quantity, dates and slug go through the edit journal (`ClientMessage::Edit`):
  `MutationJournaled` when the journal's flush returns, `Mutation` when applied. A title or body
  is a write to the Record's document (below), with the same two receipts.
- **TextOps** (Content's byte splices, C-12): applied to a replica of the Record's document
  (`transport::text_replica::TextReplica`, joined with `CollabJoin`), as the replica's own Loro
  operations; once no request is queued, each changed document leaves as one journaled
  `Mutation::Text` (applied in place by the Cell, D6). Receipts: `Journaled { through }` when the
  journal's flush returns, `Synced { through }` when applied. The Cell's own changes
  (`CollabChange`) merge into the replica and reach Content as `Body::TextOps`; if Content's text
  was not the replica's when its operations arrived (a change it had not yet seen), the operations
  are rebased over the difference and Content gets the difference rebased over them
  (`text::transform_lists`). An update the Cell refuses makes the adapter join the document again
  and show Content the Cell's text. At most 32 documents stay joined; the least recently edited
  idle one is left first.
- **Action**: Boards' typed actions (`lince_boards::outbox::Action::parse`): `assert`,
  `retract`, `number` through the edit journal; `create_thread`, `create_message` as engine actions
  whose receipt names what they made; `stop` to Fiote. The ontology's: `create_lingua` (a private
  Vocabulary owned by the Organ this Cell manages), `create_concept`, `set_identity`, `add_term`
  and `revise_definition` (against the newest version: the action does not carry the revision
  the user read), with what they made in the receipt. A variant Boards adds later, or other JSON,
  is refused.
- **Fetch / CancelFetch**: `engine::Engine::fetch_bytes`: a description asset (`asset:…`), a file
  under Lince's data directory (`files/<path>`, never outside it), or an http(s) address; at most
  64 MiB local and 4 MiB remote, and never more than asked; eight at once. A cancelled fetch is
  aborted and not answered.
- **Change**: the quantity is journaled; concept and assignee changes are refused (P-17).
- **Create**, **Delete**: engine actions. **Summaries**: titles already seen.

### State

Committed in 2cc92467 (24 November, evening). Tests: `adapter::` and `fields::` 24 pass, among
them live tests against a Cell with its edit journal (titles and bodies with both receipts, the
Cell's change reaching Content and typing merging with it, a rebase, Boards' thread and message
actions with created ids, fetch limits and containment); the board queries have unit tests only
(ranking, which changes re-run them, dates), no live test yet. `cargo check` of the binary is
clean. The field catalogue (`src/fields.rs`) names Boards' 18 fields as ids 18–35 (a one-off
exception agreed with the Program through `main`).

Measured (debug, quiet, under the lock; DECISIONS-BUS "The adapter round" 6): typing one
character into a 100 KB body, keystroke to journaled p50 about 6 ms (p95 7 ms), keystroke to
applied p50 18 ms (p95 25 ms). The apply is mostly SQLite writing the whole body per keystroke.

**Round 4 (26 November, 478874cf):** `Request::SaveFile` → `Engine::save_file` → `Receipt::Saved`
(file grants, `05u` #40); `Request::Action`'s allowlist (`actions.rs`: `create-record` of kind
sand → the engine's validated `CreateCustomComponent`, plain → `CreateRecord`; `sand-package`
receive by a catalogue row's id); Sand packages as board-style queries (`packages.rs`, a row's id
standing for the package); the ontology's Linguas and Concepts answered; field ids 36–54 (agreed
with `main`). `adapter::` and `fields::`: 39 pass (4 ignored measurements), with live tests for
each of these. The live harness points the engine's file grants at its temporary directory:
**never let a test use the default table**, which without a data-directory override is the
owner's `~/.config/lince`. Decisions and details: transport's DECISIONS-BUS and HANDOFF "Round 4".

**Round 6 (28 November; the owner's wrap-up: code only, nothing run):**

- **A Simulation's progress** (`life/karma_runs.rs`, `869f9396`; the file is Life's, edited on
  `main`'s word for this round). A Simulation's run wraps the engine's `act` in
  `engine::karma_preview::with_progress`. Its observer (`step_progress`) hears the Simulation
  service after each step and makes at most one `Progress` per 16 ms (`runs::PROGRESS_EVERY`):
  `done` evaluations of `total`, the run's evaluation limit, with the simulated day reached as
  the note (`sim_progress`). It carries no partial result. Test written and never run:
  `adapter::life::karma_runs::tests::a_simulations_step_is_evaluations_of_the_limit_and_the_day_reached`.
- **The Stage's driver settings and the engine's commands** (`25b06612`; the line is in
  `src/main.rs`, under `main`'s one-off). The engine's command runner is one more place where the
  Stage's driver settings are kept out of a child program, beside the three that the Program's
  state row for P-63 names (`--program` children, the start-up re-exec, terminal sessions): the
  program's `main` function installs `lince_stage::gpu::driver_env::remove_from` as the engine's
  `commands::set_child_env` hook. That row is the Program's and was not edited.
- Both are described, with the backend's other changes of the round (the Store's idle
  connections, the speech threads; the blob store's threads parked) and what to run first, in
  [crates/transport/HANDOFF.md](../transport/HANDOFF.md), "Approved by the owner on 27 November".

### Build and test

The adapter lives in the `lince-interface` binary crate; through the guard (see transport's hand-off for
the full command, target `target/next-backend`):

```
cargo test -p lince-interface --bin lince-interface -- adapter:: fields::
```

Build it with the Program's frame-path overrides (the list in `scripts/build-measure.sh`, with
`CARGO_INCREMENTAL=0`) so its artifacts are shared, through the guard as `backend`, and inside
the development shell: outside it the test binary does not link (`-lxkbcommon`).

`adapter::live_tests` opens a Cell database in a temporary directory; the fetch test points
Lince's data directory (a process-wide setting) at it.

### Known issues

- Content's text session is interim (C-12): it applies remote operations at their positions with
  no rebasing of its own. A remote change that reaches Content while it still holds operations it
  has not sent can land a few characters off; the adapter rebases what it can see. Content's
  session also starts from the value shown when the editor attached: a change between that moment
  and the first operation is only rebased when the adapter has already shown that value.
- Board queries: threads and messages are ordered by the Records' creation (the include orders
  by the link's); message authors are the message's own or its Organ's name; the calendar takes
  whole months (Boards ask the 1st to the 1st); completions and assertions are computed again on
  every fact batch while shown.

### Next steps, in order

1. The ontology's remaining board queries (`boards.rs`): Terms (`store::vocabulary` terms of a
   concept: `name`, `language`, `preferred`, `personal`), Definitions (`definition`, `revision`,
   `created_at`), AllAssertions (the assertion rows of every subject) and History (`head`, `body`,
   `amount`, `revision`, `created_at`); then the field writes the ontology's lists offer
   (renaming a Lingua or concept, `linguas` and `parents`, term fields) mapped in `edit`, and
   `revise_definition` carrying the revision the user read.
2. A live test per remaining board query, and a finer re-run rule than "every fact batch" for
   completions, assertions and the ontology's lists. Remeasure typing
   (`adapter::live_tests::keystroke`, ignored) after any change to the path.
3. Concept and assignee changes (`Request::Change`), when the backend's change request has them.

## From the Compositor workstream (28 November; the glue, code only, never run)

- `src/programs.rs`: dialogs follow their parents (`Window::parent`, `adopt` → `Stage::set_window_parent`); a program's own move, resize, maximise and minimise reach the Stage (`program_move`, `program_resize`, `program_maximise`, `program_minimise`, then the Compositor's `pointer_taken`). Details: `crates/compositor/DECISIONS.md`, the glue section.
- `src/programs/automation.rs` (new): desktop automation for external helpers — the product's contract as it is, the snapshot, the permissions, invocations run through `Stage::asked_command` onto the command table, and `AutomationLink` (status, revoke, a helper's connection).
- Shared files, small additions: `config.rs` (`--helper GRANTS=CMD`, `WindowOptions::helpers`), `window.rs` (`Started::automation`, the Park page's rows through `programs::park_page`, the helpers' launch), `crates/component-hosts` (`ParkAutomation`), `crates/workspace/src/edit.rs` (the Park tab calls it).
- Left for the Program: workspace names and the focused native item for automation's snapshot; `AutomationLink::helper` for session programs started with capabilities (then `--helper` can go); whether the program is the session, for `session.logout`.

## Item properties and a Sand's settings (28 November, by Elements; written, never compiled)

- `src/item_properties.rs` (new; `mod` line in `main.rs`, install line in `window.rs` after Insight's): `lince_component_hosts::ItemRecords` for the workspace components' "Record properties" page. Attachments by uid in one signal; the values through `RecordQuery::Record` on one subscription of Content's own range; "Open attached Record" places a Record view saved by its uid.
- **Left:** attachments are not saved (a placement setting `record-properties.uid` for elements, the window profile Record for windows); the last attached Record's subscription stays open under the panel's item while nothing is attached.
- `src/sands.rs`: one install line for `lince_component_hosts::SandSettings`.

## The driver (28 November; chunk 5e's `laboratory`; code only, never compiled, never run)

The Laboratory: the program driven by the names of its
controls, cases run against a Cell and a workspace of their own, and a report. This is the
"`window --drive FILE`" design of "Next steps" 0, built as a command of its own; what those
lines say is not in the tree is now `src/driver.rs`, `src/driver/` and `cases/`.

**How a case is run**

```
lince-interface drive cases/protein-filter.case            # one or more case files
lince-interface drive --suite all                          # the bundled interface cases
lince-interface drive --suite edit --host headless --report /tmp/r.json --keep
lince-interface drive --suite all --list                   # what would run, and what each covers
```

- **Isolation (`driver/suite.rs`).** The command's data directory is always a new
  `$TMPDIR/lince-drive-<pid>-<time>`, whatever `--data` says (`config::parse` sets it). The
  command opens no Cell: it starts `lince-interface drive --one <root>/case-N FILE` for each case
  (`--one` is refused unless the directory is inside a `lince-drive-…` directory of the temporary
  directory). That process makes the fixture scene with no Records, the Records the case's
  `record` lines ask for, then calls `window::run` with `WindowOptions::drive`, and writes
  `result.json`. The directories are removed when every case passed; kept with `--keep` and when
  one failed (`report/` holds the crops and pictures). A case has `--limit` seconds (300).
- **Hosts.** `--host null` (the default): `Stage::new_null` on `NullHost`, no GPU.
  `--host headless`: the GPU's headless output, whose picture is read back
  (`StageCtl::Snapshot`) for `painted` and `snapshot`; on the null host those two steps are
  recorded as skipped. Never a window, never the displays. The output's size and scale are the
  case's (`output WxH scale S`, device px). **A headless run uses the GPU: by the owner's rule
  only under `tools/hang-watch.sh`, after lavapipe.** No GPU-path code was written: the capture is
  the Stage's existing `Snapshot`.
- **The suite (`--suite all|protein|edit|input`).** The bundled cases tagged `interface`, the
  mandatory Protein case first in every selection. Before anything runs, the requirements of
  `institute/trails/Lince.lingua` are read (`lingua::requirements::discover`) and tied to their
  cases (`driver/requirements.rs`, the old rules unchanged: every requirement maps to exactly one
  case, a stale mapping is refused, the first case is `protein_area_filter_visible_and_selectable`;
  added: a case's `covers` line must agree with the mapping). Any other word after `--suite` runs
  the bundled cases with that tag: `components`, `showoff`, `stress`, `resources`.
- **From the running program.** The Information page's "Laboratory" button ("open-laboratory",
  `insight.rs`) calls `driver::laboratory::open`: the Laboratory's panel is placed (below, "The
  panel"); its selections run `drive` as a process at the base priority, one at a time, each
  run's summary said in a line too (`World::notices`) with the report's path.
- **In `window::run`** (five hunks): the driven Stage host; no wait for the relation view's cards;
  `driver::run::run` just before the hold; `"drive"` in the record. `adding.rs`: `Job::Locate`
  and `Adder::locate` (`Stage::control_on_screen` and whether the item is hidden, answered on
  the Stage thread).

**The case file's form** (`driver/case.rs`; one step a line, `#` comments, texts in double quotes)

| Line | Meaning |
| --- | --- |
| `case NAME`, `covers ID…`, `tags WORD…`, `output WxH [scale S]`, `timeout SECONDS`, `record KIND "Title" ["Body"]` | the head, before the first step |
| `ROLE "Name" [#N] [in "Item title"]` | a control: `button field combo label group check list row image slider dialog tabs tab window any`; an item is a `group` named by its title; of several, the one on the output (the last in tree order) |
| `click T`, `right-click T`, `hover T` | the pointer through the Stage's hit test: motion, a look whether the control moved, press, release |
| `key CHORD`, `type "text"` | `StageCtl::KeyEvent` (a US layout in `driver/input.rs`); a character without a key is committed as an input method does |
| `choose T "Choice"` | a dropdown opened by a click, the choice's button clicked |
| `wait for T [STATE]`, `expect T [STATE]`, `wait gone T` | polled until the case's timeout. States: `shown`, `absent`, `value "…"`, `focused`, `checked`/`unchecked`, `expanded`/`collapsed`, `selected`/`unselected`, `enabled`/`disabled`, `left N`, `top N`, `width N`, `height N`, `box X Y W H`, `above T gap N`, `inside` (the usable rectangle), `count N`, `painted`; measures take `within T` |
| `wait rest`, `sleep S` | output idle, text quiet, layout at rest, no frame for 250 ms |
| `place "Store name"`, `emit "event" [item "Title" \| text "…" \| number N]`, `command "/path"` | the store's `add_item`; a named event from the root scope; the command table through `Op::RunCommand` |
| `usable X Y W H`, `edit on\|off`, `camera X Y [zoom Z]` | the Stage's control lane |
| `snapshot "name"`, `tree`, `resources` | the output as PNG in `report/`; the accessible tree with boxes; the memory audit |
| `stress "Store name" [budget MS] [limit N]`, `components` | items added, doubling, until a forced redraw takes longer than the budget; every store kind placed and required to show controls |

A failing step ends the case with its file, line, reason and the accessible tree at that moment;
each step's record has its duration and the frames the Stage drew.

**How controls are found** (`driver/find.rs`): a closure posted to the Content thread walks
`World::rows.semantics` (no name index is kept in the real loop): the name is
`Semantics::name`, else `World::text_of` (a field: its static name only); the value is the
field's text, `Semantics::value`, else `text_of`. `World::region_of` gives the item, slot and
box; `Adder::locate` turns that into logical px on output 0.

**`painted`** (`driver/run.rs`, `05am` §5): on the picture, inside the control's box, the pixels
whose contrast against the box's most frequent colour is at least 3; three per character of the
name and twelve at least; a failed check writes the crop. **The no-GPU readable definition
(`05am` §4: glyph coverage, clip, cover) is not evaluated on the real program**: Content's stage
double has it (`harness::readable`); here "shown" means built, not hidden, and on the output.

**Bundled cases** (`cases/`, embedded in the binary): `protein-filter.case` (the mandatory case,
`05am` §3, steps 1 to 18 but 15: the draft is not visible by name, its effect is steps 17 and 18),
`edit-panel.case` and `edit-panel-narrow.case` (`05am` §6), `components.case`, `showoff.case`,
`stress.case`, `resources.case`.

**What has never run: all of it.** Nothing here was compiled (the owner's order). Tests written
beside the code: `driver::case::tests` (2), `input::tests` (2), `requirements::tests` (3),
`suite::tests` (2), `laboratory::tests` (1). Guesses a first run will settle:
- the titles `in "Protein Castle"` and `group "Relation Castle"` (the placements' titles are
  taken to be the items' titles), and that the editor's rows are the labels "Row 1", the status
  "Live" and the Records' titles;
- whether focus is on the choice's button after `Tab` in the dropdown (the stage double's test
  reads `World::focus` the same way);
- `run_stage` on `NullHost` (it is generic over the host, and had only GPU hosts until now);
- `wait rest` with a blinking caret (frames may never stop: the step then fails after 40 s);
- the fixture scene with zero Records (`fixtures::generate` with `records: 0`).

**Not ported, with the reason** (its line stays unticked in `port-chunks.md`):
- `laboratory/fiote.rs`, **built in two parts and ticked (28 November night; code only, never
  compiled or run)** — the second part, written after the paragraph "Not built" below, replaces
  it: **"Test real Fiote conversation"** and **"Cancel conversation test"** in the Laboratory
  panel (`driver/panel.rs`, `greet`) start the run `panel::GREETING` in the user's own Cell;
  `Adapter::laboratory_run` (`adapter/insight.rs`, one call added to the run dispatch in
  `adapter/mod.rs`) reaches the Cell's assistant: `laboratory_prepare` on the first Fiote with
  its chosen connection (tools off for the test thread), the greeting sent as any user message
  (`CreateMessage`), `laboratory_verify` (the finished reply read back, two minutes at most).
  The report shows as the panel's status and lines (outcome and detail; connection; stage and
  time; whether the reply was kept; the reply) and goes into "Export results". **Changed** from
  the old panel: no choice of target, model or reasoning (the first Fiote, as it is set up); a
  connection that is not set up is refused with the backend's line and set up in the Fiotes
  element, not through a browser opened here; the conversation is not shown inside the panel
  (it is retained: the Fiotes element shows it). To check first: that a user message made with
  `CreateMessage` in the test thread starts the Fiote's turn (the old view sent it through the
  thread view's own send), and that "Cancel" (the run's Stop aborts the wait) leaves the turn
  to finish by itself.
- The first part, as written before that:
  - **Built: the assistant driven by a case.** `cases/fiote-request.case` (tag `fiote`:
    `drive --suite fiote`; the panel's "Assistant check", `Selection::Fiote`) places the store's
    "Fiotes", opens its "Assistant" page and drives codex's request form by its names (the field
    "Assistant request", the buttons "Send assistant request" and "Inspect last request", the
    status "Assistant request status"): an empty request is refused with "Write or attach an
    assistant request", the greeting (`cell::fiote::laboratory::HELLO`'s words) is typed, sent,
    and the status line must then say something else. New state for that: **`other "…"`**
    (`State::Other`, `driver/case.rs`, `run.rs`): the control shows some text and not this one
    (`other ""`: anything at all); what it shows goes into the step's record (`shows`), so the
    report holds the assistant's answer. Guesses a first run will settle: that the page's first
    "Inspect" leaves a text in the status ("No previous request in this view"); that a case's
    Cell has the assistant's host at all (else every line reads "Fiote is unavailable in this
    Cell" and step 1 says so).
  - **Not built: the greeting through the user's own connection, with its report** (the old
    panel's "Test real Fiote conversation": target, model and reasoning choices, "Run",
    "Cancel", the report with provider, model, elapsed time, the reply and whether it was
    kept). A case's Cell holds no Fiote and no connection, so this cannot be a case: it runs in
    the user's Cell. The backend has all of it (`cell::fiote::laboratory`: `laboratory_choices`,
    `laboratory_prepare`, `laboratory_verify`; no backend change). What is needed here: a run of
    the adapter that reaches `CellRuntime::fiote` (the `Run` trait only gets the engine: the
    family handlers that get the runtime are methods of `Adapter`, as `adapter/media.rs` and
    codex's `adapter/fiote.rs` are, so one line in the adapter's run dispatch), and a section of
    the Laboratory panel (`driver/panel.rs`) with the choices, "Run", "Cancel" and the report's
    lines. A connection that is not set up is the Fiotes element's to set up ("Connections"),
    not a browser opened from here.

**Added the same evening (code only, never compiled, never run)**
- **`cases/protein-lifecycle.case`** (`drive --suite lifecycle`): preview in a Protein Castle,
  "Change presentation…" for the cards, an update, "Undo presentation" for the removal. New step
  `retitle "Title" "New title"` (`driver/run.rs`): a text edit of the title of the Record a live
  result shows, on the Content thread. Names read from the code, not from a run: the status line
  is the label `status`, a result's value is a label named by its column (`Title`), a card's
  title is the label `head`; `protein-filter.case` was corrected the same way.
- **The panel** (`driver/panel.rs`; the store's "Laboratory", kind `laboratory.panel`;
  "open-laboratory" places it, one per program). A selection starts `lince-interface drive` as a
  process at the base priority and reads its standard error for progress ("case N of M", the
  failures); "Stop" writes the run's stop file (`drive --stop FILE`: the suite ends the case in
  flight and starts no other; the report says `stopped` and `total`); "Run all" is
  `--suite all,lifecycle,components,resources` (several selections, comma-separated); "Stress"
  writes a case with the panel's frame budget (20 or 40 ms) and Sand limit (8,192 or 32,768);
  "Export results" writes the session's reports and the resource table to
  `$TMPDIR/laboratory-<time>.json`. Its state (`panel::Lab`) is made under the root at first use:
  nothing was added to `window::run`. Dropped: "Behavior", "Load Park report", "Return", the
  gallery's "Previous"/"Next" (the module comment says why).
- **Resources** (`driver/resources.rs`, the panel's "Sand resources", "Sort resources", "Next
  Sands"): per element, Content's live rows, text bytes, fields, rows taking input, lists, its
  queries with the Records they hold, its cards; from the Stage (`Adder::standing`, a new `Job`)
  its workspace, hidden, what moves it, moved within a second (`last_move_ns` is compared with
  `lince_wire::now_ns()`: check the clock at the first run). Start-up issues: no builder, shown
  and not built, a query that ended or still loads. Not counted: pictures, GPU memory or time per
  element; the graphics device's line.
- **The Showoff workspace** (`driver/showoff.rs`, the panel's "Showoff workspace"): a saved
  workspace named "showoff", shown if it exists, else created and filled in one action
  (`store::add_at` at the canvas's origin, sent right after `workspace::show`: the Stage thread
  carries both out in order; the items are declared for the canvas Content believes shown then —
  check the Sands list of the panel after the first run). Not there: the shader mesh, the 3D
  sculpture, the workbench's Room and bracket (drawing work on the 3D layers), and the scene
  inspector's Showoff-only controls (they need an example scene and the request lane in
  `scene_doc`).

**Next:** compile; run `drive --suite all` (null host) and fix the names it reports; a lavapipe
run with `--host headless` for the paint checks; open the panel and run "Edit checks", then
"Stop" during "Run all".

**The adapter, from the same agent (chunk 5b, `record_binding/cursors.rs`):** Content can show
remote collaborators' cursors (`lince_content::remote_cursors`, `World::set_remote_cursors`), and
the adapter now feeds it (28 November night; `cargo check` only, never run):
`ServerMessage::CollabCursors` → `Adapter::cursors_listed` → `text::Doc::remark` →
`Body::RemoteCursors`, with presence events heard by the run loop and one more timer in its
`select!` (`CURSOR_RECHECK`). What it does, the one backend method it uses
(`TextReplica::cursor_byte`) and what still waits (this side's own cursor is not announced;
documents are joined at their first edit) is in `crates/records/HANDOFF.md`, "Waits on
the backend".

## Chunk 5e's life, files and media lines (28 November evening; written only, never compiled or run)

- **The Time Castle's sound** (`src/life/cues.rs`): Life's speech is the `fiote.input` `Read` run (the Cell's
  one voice); a blip goes through `lince_component_hosts::SoundCue`, installed by `media::install` on the one
  audio service of `src/media/devices.rs`. Nothing here creates a service.
- **The clock's schedule source** (`src/life/source.rs`): `edit-schedule-source` emits Records'
  "edit-query" for the clock; `records::edit_query` starts the editor from `life::source::query_of`, and a
  clock's editor is declared with `protein::Scope::Clock`; "query-run" on a clock sets its filters and work
  order (`Life::set_castle_schedule`).
- **A listening Area's projection preview**: `lince_component_hosts::ProjectionPreview`, installed in
  `life::install`, looked up at the end of the Protein Area's builder (`crates/components/src/protein.rs`).
- **A run's saved output** (`src/adapter/files.rs`, `Commands::output`): the reader obeys the component's
  `Playback` and no longer ends by itself.
- **A source's preview** (`src/adapter/insight.rs`, `PreviewResource`; `lince_component_hosts::SourcePreview`
  installed in `src/insight.rs`); `Cargo.toml` names `lince-resources`, and `crates/life` names
  `lince-component-hosts`: `Cargo.lock` gets both lines at the first build.
- Not done: `message_content/attachments.rs` (a WAV attachment's playing is codex's `MediaPreview`; its
  adapter refuses `message-attachment:` sources).

### Canvas, topology and physical workspaces

The local Cell registers the Canvas Actions endpoint when the workspace opens. The worker reads the journal and Stage selection and applies accepted changes in a single guarded batch. The open scene inspector shares its published revisions, drafts and receipts with that endpoint. The Store hosts topology controls and physical installation controls. Spatial creation and rectangle selection use the saved working plane and selection depth.

A Kanban blueprint carries its source and seven column Areas. Derived cards follow the position, rotation and scale of their column. The layout editor preserves each axis’s overflow setting and supports grids up to 128 columns. Drawing and picking observe the same aperture when Stage enables placement clipping. A grabbed card keeps its source layout slot so a Fit column and its siblings stay in place.

A local task can move between flat and tilted columns. The spatial picker uses the card’s grip point and the visible destination face. On release the Cell checks the current publication, source and destination rules before applying the transition. Quantity-only rules retain their exact decimal operation. An Organ-backed board uses its authenticated Protein publication for column membership and signed actions for editable Record fields. Losing access releases the rows.

Physical Workspace follows the active installation’s assigned placements, live Kanban columns, cards and pointer markers. Selecting a card captures its identity and revision. Releasing it requests a Cell transition after the current column rules and Record filters have been applied. The calibration preview displays a grid, centre and four corner markers and disables placement gestures on that surface. The installation can open a dedicated Wayland window for each projector. It warps assigned Sand text, Record heads and quantities, scoped Fiote replies, Kanban cards and pointers through the calibrated surface. Opening a window starts it black. Blanking, disconnecting, leaving the workspace or closing the controls revokes its frames. Current CPU mesh pictures appear on assigned local placements and visible Kanban cards and are clipped to their tiles. Flat and volume effects still need a Stage image export scoped to one placement and revision.

### Shader Castle and Sand surfaces

The Shader Castle looks up local Records and Records shared by an authenticated Organ. Drafts follow the Organ and Record across selection changes. Publishing sends a revisioned extension through the issuing Cell or its signed Organ session. A missing or withdrawn Record releases its preview. The surface editor saves Castle defaults and per-Record overrides in the scene journal. Undo and redo update the displayed surfaces. A Sand can use a referenced program or use its own program with the referenced quantity.

A floating effect has its own presentation above the Record, with the configured gap, size, elevation and orientation. A billboard follows the camera. Spatial views can show the surface or marched volume image on a private sphere or display the effect’s authored mesh. The Stage volume image uses a fixed camera. Planar views keep the volume image on the floating square. Releasing the Record removes the effect and its private material.

The existing Stage paths show selected programs on authorized placements. The Castle mounts surface and volume previews through Content’s embedded effect slot. With CPU mesh previews enabled it also displays the selected Record’s mesh shape, generated geometry, deformation and colour, with a rotation control. It uses the authored quantity, volume density and march quality, and displays diagnostics at the corresponding source lines. Numeric bindings drive rule selection and supply eight values and presence flags to the placed and embedded program adapters. CPU mesh stages consume these slots by name for vertex generation, deformation and colour. The surface and volume adapters still need to fill their WGSL vectors.

Configuration applies the primary Cell’s confirmed language to mounted controls. WAV message attachments use the issuing Cell’s attachment reader and playback consent. The laboratory can address the Fiote text field “Assistant request”, button “Send assistant request” and status “Assistant request status”.
