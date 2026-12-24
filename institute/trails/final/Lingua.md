# Lingua

[Final](README.md) · [Six example Commands](../ergon/hephaestus/computer-science/programming-languages-and-implementation/lingua/) · [Editor tests](../../../crates/ide/tests/command.rs) · [Sync tests](../../../crates/engine/tests/file_sync_lingua.rs)

## Collect the latest results

The focused local runs passed 15 parser tests, 7 Command and IDE interaction tests, and 5 interface adapter tests. The adapter tests include Record and concept lookup in a temporary database. The final export change still needs an end-to-end check.

- [ ] Collect `syncNative.log`, `nativeEditorRetry.log` and `parserFinal.log` under `target/lingua-sync-results-rsWWPD46/`. Check that the tested revision includes the final identity fix and that the concurrent file sync test compiles and passes. Repeat any missing checks in the Nix shell with disposable HOME and XDG directories.
- [ ] Export manually selected Lingua Commands through both the CLI and file sync. Cover no identity, `is #report` and `is #command`. Import into a second database and sync again after restart. Verify the same UID, identity, language and source, with no duplicate, rewrite or conflict. The earlier failure was “The previously selected meaning is unavailable” on the report.
- [ ] Sync all six examples, edit in both directions and verify that sync neither executes scripts nor creates Records from declarations inside them. An ordinary `lingua` example in a non-Command description must remain documentation.

## Check the interface

- [ ] In Command, an editable Command Record and an IDE tab, try `@` and `#` against saved data, local variables and built-in functions. Check Ctrl+Space, Escape, stale replies, hover explanations and Ctrl+click navigation. Ordinary clicks, selection and copying should still work.
- [ ] Switch between plain and code editing, format, undo and reopen. Check Raw, Pretty and Side by side on Command and ordinary Records. Verify Bash is the default for new Commands, changing language preserves the text, and only an explicit Run executes the current script.
