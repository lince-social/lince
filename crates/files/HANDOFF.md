# lince-files — hand-off

The file components on the content core (the Files workstream, round 1, 28 November): the file explorer, the Operation Sand, the Command Castle, the document viewer, and what a drop becomes. What each does is `PARITY.md`. Built by `crates/components/PORTING.md`; the crate depends on `lince-content` and `lince-controls` only.

**Nothing here has run.** By the owner's order of 28 November the code was only compiled (`cargo check --tests`: this crate on the shared tree; `lince-interface` with these components from a clean snapshot of the commit, because the shared tree did not compile while it was written). The tests beside the code were never run. Run them first.

## State

- Commits: `5f07301f` (the crate, the Program's side, the adapter), `bbf17f4d` (the document viewer's credits in the Program's licences list) and the one after it (a duplicate line of the root `Cargo.toml` taken out).
- `.agents/port-chunks.md`: every listed file of `file_explorer`, `command_castle`, `operation` and `document_viewer` is ticked, and `external_drop` except `external_drop/worker.rs` — the previews it prepared (a picture's pixels, a 3D model's import, a link's download) have no counterpart, because the Image Sand, the Link Sand and the model import are not on the new core yet (item 5 below).
- `ide` went to another workstream (`crates/ide`).

## What is where

| Part | Files |
| --- | --- |
| The components | `src/explorer.rs`, `src/operation.rs`, `src/command.rs`, `src/document.rs`, `src/drop.rs`; installed by `Files::install`, built by `Files::builder(Kind)` (`src/lib.rs`) |
| The contract with the Program | `src/runs.rs`: `FilesRun` (a run's spec as JSON), the reply types, `place` (a grant's source and a path inside it), `Mailbox` (what a following run says), `doc::tile_source` (a document strip as a picture source) |
| The Program's side | `crates/interface/src/files.rs`: kinds `files.explorer`, `files.operation`, `files.command`, `files.document`; their saved settings; `open-file` and `place-dropped` placed; drops heard; the Operation's commands |
| The adapter | `crates/interface/src/adapter/files.rs`: `Adapter::files_run` (every `FilesRun`), `files_fetch` (a document strip as a PNG), `catalogue` (the Operation's query) |
| Hunks in shared files | `crates/interface/src/adapter/mod.rs` (`mod files`; a branch in the `Run`, `Fetch` and `Subscribe` arms), `store.rs` (four `KINDS`, one `COMPONENTS` line), `window.rs` (the install line), `main.rs`, `programs.rs` and `adding.rs` (a canvas drop handed to Content), `crates/interface/Cargo.toml` (`lince-files`, `lince-editor`, `lince-document`, `image`), the root `Cargo.toml` and `Cargo.lock` |

## How it works

- **No path reaches a component** (`05u` #40). A root of the explorer is a folder grant from the interface's picker; every entry is a place, `file:<token>/<path>`. The adapter resolves a place inside its grant: the grant's folder is opened as a `cap-std` directory (`lince_editor::files::Scope`) and everything under it is reached through that directory. A change of files needs a grant for reading and writing.
- **Everything that touches the disk or the backend is a run** (`World::run`, Content's C-122): listing, searching, a change of files, watching, a Command's start, stop, history and output, a document's description and layout. All of them enter the adapter through one branch (`Adapter::files_run`), not through `runs::RUNNERS`, because a Command's runs need the Cell's command host, which a `RUNNERS` parser does not get.
- **A run that follows something** (a watch, a Command's history) reports through a `Mailbox`, its partial result: progress is latest-only, the mailbox loses nothing. The component empties it in an effect that reads the run's state.
- **Nothing runs while a component has no rows**: each builder registers an `on_cleanup` that forgets its following runs; they start again when the component is built.
- **A Command's output** is parsed in the adapter (`lince_components::terminal::Vt` into `lince_content::term::TermShared`), and the castle shows that screen with `World::terminal`.
- **A document's page** is a virtual list of strips, each `World::image_source` with a `doc-tile:` source; the adapter renders the strip on the `documents` worker thread (it keeps the two documents used last and ends after a minute without work) and answers with a PNG.

## Not done, in the order to take it

1. **Run the tests** of this crate, of `crates/interface/src/files.rs` and of `crates/interface/src/adapter/files.rs` (two of the adapter's use a temporary folder).
2. **Try each component once in `lince-interface`.** Most likely to need a correction, because they could not be seen: the grid's cells per row and the list rebuilt on a resize (`explorer::list_host`); the Operation Sand's height following its suggestions; the document viewer's sideways scroll at a zoom above 1 (a list inside a box that scrolls on x) and where a document reopens (`document::Store::strip` reads the list's live rows); the terminal view of a run's output inside the scrolling history.
3. **`file-moved`** (the explorer sends it after a rename or a move) has no listener: an editor showing the old place should follow it (`DocStore` has no re-key yet; the editor is `crates/ide`'s now).
4. **An item's place at a drop**: done by the Sands workstream (28 November) — what a drop places goes where it was dropped (`PlaceDropped::at`, `store::add_at`; `crates/sands/HANDOFF.md`, "A drop's point").
5. **Pictures, links and 3D models dropped**: done by the Sands workstream — the chooser offers the Image Sand, the Link Sand and the 3D model when the Program installed `lince_component_hosts::DroppedSands` and `DroppedModels`, and shows a dropped picture's preview; `crates/interface/src/sands.rs` places them (it hears `place-dropped` beside `files.rs`). Dropped text is the Sands' Editable text Sand now, no longer a composition.

## A run's saved output read back (chunk 5e, `terminal/run_view.rs`; written only, never compiled or run)

- `FilesRun::CommandOutput`'s partial result is now an `OutputView` (`runs.rs`): the screen and a `Playback`
  the component asks through (`Ask::{Start, Next, Follow}`), the reverse of a `Mailbox`. The adapter's reader
  (`crates/interface/src/adapter/files.rs`, `Commands::output`) starts following, reads one journal page per
  "From start" or "Next output", everything on "Follow latest", and says how the reading stands in its
  progress note (`OUTPUT_LOADING`, `OUTPUT_FOLLOWING`, `OUTPUT_PAUSED`, `OUTPUT_END`). It no longer ends by
  itself when a finished run was read whole: it goes when the output is closed (`forget_run`).
- The Command Castle (`command.rs`, `run_entry`) builds the output's rows once per reading (a memo of the
  `OutputView`), with the three buttons and the status line under the screen.

## The Command Castle's last parity items (1 December, code only, not photographed)

- **Its Area of influence**: `interface/src/files.rs` `placed` / `add_command` place the castle
  over an Area named "Command Castle" of its size, one group (the store's entry, and the Record
  Castle's Command form through `records::command_chosen`), as Fiote's (`fiote::placed`). The
  castle saves the Area's placement as `command.area`; "Cancel" on a castle that never showed a
  Command calls the Program's `close_command` (`Files::set_command_close`), which removes the
  castle and finds the Area's item among the Areas by its placement (`Adder::pids`). A castle
  saved before this has no Area and closes alone.
- **"Licenses and credits"** (`src/credits.rs`): first in the controls row, before "Show output on
  Run", its cards 240 high under the row; and at the end of a run's "Terminal" panel row, its cards
  under the status. Hidden, they take no room (`credits::block`, a column of no gap).
- **Paste into a running command**: "Paste" after "Copy screen" in a run's "Terminal" panel. While
  the reading follows a run under way (`OUTPUT_FOLLOWING`) the clipboard's text goes as
  `FilesRun::CommandInput` (the adapter's `Commands::input`, the command host's `Request::Input`);
  otherwise the panel's status says "This output is read-only".
- **Typing into the run's screen** (`command::typing`): while the reading follows a run under way
  (`OUTPUT_FOLLOWING`, now the old "Following output · click the terminal to type") the screen
  takes the keyboard; keys (`key_input`, the terminal's bytes) and text go as `CommandInput`.
- **The Area follows a resize**: the castle's builder calls the Program's `follow_command` on every
  change of its box (`Files::set_command_resized`); the Stage gives the Area the castle's centre
  and size (`Stage::follow_box`), saved outside every undo group.
- **The drop chooser** (`drop.rs`): "Release to choose a Sand" while another program's drag the
  canvas takes goes on (`files::drag_over`, from `programs.rs`' `DragStarted` / `DragEnded`);
  the panel covers the output, at most 85 % high, scrolling; a dropped picture's preview is on the
  canvas where it was dropped (the Sands' `media::drop_preview`, at 45 %), not in the panel.

## Waits on the backend

- **A document over 64 MiB**: `engine::fetch_bytes` stops at its local limit; the old viewer read 256 MiB.
- **"Keep offline"** for a document: the engine's sources library is not reachable from the interface.
- **A folder grant after a restart**: only a pinned element's grant is restored (`grants.rs`, P-39); an explorer on the canvas says its grant is gone. Whether canvas explorers should keep theirs is the owner's choice (`05u` #40).
- **Lince's own data folder as a root** (`files/`): the engine does not say where it is; the explorer shows granted folders only.

## Build

```
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-files CARGO_BUILD_JOBS=2 \
  RUSTC_WORKSPACE_WRAPPER=$PWD/.agents/reports/interface-architecture/tools/lince-rustc-wrapper.sh \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh files check -p lince-files --tests
```

and the same with `-p lince-interface` (it builds into `target/next-backend`, 07 §3).
