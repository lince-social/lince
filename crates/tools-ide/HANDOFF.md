# tools-ide: hand-off

The IDE on the content core: the port of `crates/interface/src/native/ide*` (chunk 5 of
`.agents/port-chunks.md`). What it can do, line by line: `PARITY.md`.

## Where things are
- `crates/tools-ide` — the tool. `runs.rs` is the typed contract with the adapter; `state.rs` the
  kept state and what the controls do; `project.rs` the folders' tree and the search; `lang.rs`
  the language tools; `view.rs` the rows. It depends on `lince-content`, `lince-components` (the
  code editor and its documents) and `lince-controls`.
- `crates/components/src/editor.rs` — the code editor gained what a host needs (one-off, the
  editor's owner has no active agent): `dirty`, `conflict`, `pulse`, `read_disk`, `use_disk`,
  `keep_local`, `mark_conflict`, `save_as`, `save`, `undo`, `replace`, `apply_edits`, `select`,
  `go_to_line`, `mark_lines`, `indent`, `find`; three syntax families; the find bar's options,
  replace and "go to line". Every editor has these, not only the IDE's.
- `crates/next/src/ide.rs` — the kind `ide.castle`, its settings, `declare` and `forget` (the
  tool is installed at its first item: it needs `Placing::tools.docs`, so there is no line in
  `window.rs`). `store.rs`: one `KINDS` entry and one `TOOLS` entry.
- `crates/next/src/adapter/ide.rs` — the runs, listed in `adapter/runs.rs` `RUNNERS`.

## State
Written and compiled (`cargo check --tests` of `lince-components`, `lince-tools-ide` and
`lince-next`). **Nothing has run**: no test, no live use (the owner's order of 28 November). Tests
are written beside the code: `editor.rs` (the lexer's families, search options), `runs.rs`,
`lang.rs`, `lib.rs`, `next/src/ide.rs`, `adapter/ide.rs`.

Run first, when tests may run: `cargo test -p lince-components editor`, `-p lince-tools-ide`,
`-p lince-next ide`. Then by hand: open a folder, open a file, edit, save, change the file
outside, connect `rust-analyzer`.

## Left (not built)
1. **Recovery drafts** (`ide/recovery.rs`, unticked). The product kept unsaved text beside the
   workspace and gave it back after a crash. The plan: an IDE run that writes a draft per dirty
   document a few seconds after its last edit (the adapter resolves the place and stores the path,
   the name and the text in the Program's data directory, as `next/src/drafts.rs` does for
   threads) and drops it at a save or a discard; a run that lists them at start; "Recover drafts"
   opens each as a document of its own (`DocStore::open`, no file) that "Save as…" turns into a
   file, or puts the text back in the tab whose grant still covers the path. A grant does not
   survive a restart unless the Program keeps it, so a draft cannot simply be reopened by place.
2. **The folders' divider** (PARITY 4) and **the gutter** (PARITY 16): they wait on a
   drag-resize control and on Content's code view.
3. **Credits** (`ide/credits.rs`, unticked): entries for the editor crate's libraries in
   `next/src/licences.rs`, the Program's file.
4. **Hosting the File Explorer** instead of the IDE's own tree (PARITY 3): needs `tools-files`'
   "open-file" to carry its sender, or a host callback. Until then the tree is `project.rs`.

## Waits on the backend
Nothing. File access is the engine's grants as they are; the language tools and the project
search are `lince-editor`'s, run from the adapter.

## Known limits
- `lince_editor::lsp` starts two worker threads ("editor-tools") with the first language server
  and keeps them for the process's life.
- Two IDEs that connect the same language in the same project share the table's newest server:
  the older run keeps its own until it is stopped.
- A file's saved-state mark compares revisions: undoing back to the saved text still shows "•".
- `Syntax::Hash` gives Nix no block comments (`/* */`).

- From the Program (28 Nov): a file or folder moved or renamed in the file explorer is sent from the root as `lince_tool_hosts::SOURCE_MOVED` ("source-moved") carrying `lince_tool_hosts::SourceMoved { from, to }`, each a grant source with the path inside it. Listen at the root and re-point an open tab whose source is `from` or under it; nothing follows a move yet.
