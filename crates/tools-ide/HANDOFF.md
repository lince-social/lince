# tools-ide: hand-off

The IDE on the content core: a project's folders and search, tabs of the code editor, the
language tools, and drafts kept across runs. What it can do, line by line: `PARITY.md`.

## Where things are
- `crates/tools-ide` — the tool. `runs.rs` is the typed contract with the adapter; `state.rs` the
  kept state and what the controls do; `project.rs` the folders' tree and the search; `lang.rs`
  the language tools; `view.rs` the rows. It depends on `lince-content`, `lince-components` (the
  code editor and its documents) and `lince-controls`.
- `crates/components/src/editor.rs` — the code editor gained what a host needs (one-off, the
  editor's owner has no active agent): `dirty`, `conflict`, `pulse`, `read_disk`, `use_disk`,
  `keep_local`, `mark_conflict`, `save_as`, `save`, `undo`, `replace`, `apply_edits`, `select`,
  `go_to_line`, `mark_lines`, `indent`, `find`, `saves`, `loading`; three syntax families; the find bar's options,
  replace and "go to line". Every editor has these, not only the IDE's.
- `crates/interface/src/ide.rs` — the kind `ide.castle`, its settings, `declare` and `forget` (the
  tool is installed at its first item: it needs `Placing::tools.docs`, so there is no line in
  `window.rs`). `store.rs`: one `KINDS` entry and one `TOOLS` entry.
- `crates/interface/src/adapter/ide.rs` — the runs, listed in `adapter/runs.rs` `RUNNERS`, and the
  recovery drafts' store (`<data>/ide-drafts/`, named at start by one line in `window.rs`).

## State
Written; **not compiled as it stands and never run.** The first three commits were checked
(`cargo check --tests` of `lince-components` and `lince-tools-ide`; `lince-interface` reached type
checking with no error in the IDE's files while another crate was mid-edit). After that the
owner ordered no cargo at all: recovery drafts (the editor's `loading`, `runs.rs`' three draft
runs, `state.rs`' draft code, the adapter's store, the line in `window.rs`) and the credits were
written against the code as read and wait for main's compile pass. Tests are written beside the
code: `editor.rs` (the lexer's families, search options), `runs.rs`, `lang.rs`, `lib.rs`,
`interface/src/ide.rs`, `adapter/ide.rs` (the project inside its grant; a draft kept, replaced, given
back and dropped).

When cargo may run: `cargo check -p lince-tools-ide --tests`, then `-p lince-interface --bins --tests`
(with `RUSTC_WORKSPACE_WRAPPER`, 07 §3), then the tests `-p lince-components editor`,
`-p lince-tools-ide`, `-p lince-interface ide`. Then by hand: add a folder, open a file, edit, save,
change the file outside, connect `rust-analyzer`, quit with unsaved edits and recover them.

## Left (not built)
1. **The gutter** (PARITY 16) is Content's `code_gutter`; the folders' divider (PARITY 4) is built
   (29 November, parity cleanup: drag to resize, saved as `ide.sidebar`; "Extract"; the IDE's own
   "Licenses and credits").
2. **Hosting the File Explorer** instead of the IDE's own tree (PARITY 3): needs `tools-files`'
   "open-file" to carry its sender, or a host callback. Until then the tree is `project.rs`.
3. **A question at exit** for unsaved files (PARITY 28): drafts cover it up to two seconds.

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

- A moved or renamed file keeps its tab: `interface/src/ide.rs` hears the Program's "source-moved"
  and `Ide::moved` re-points the tabs and their documents (`editor::moved`). An editor of its own
  (the Program's `editor` kind) still saves the old source in its settings: that is the Program's.
