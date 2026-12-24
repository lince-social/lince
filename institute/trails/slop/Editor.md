# IDE and code editor

- [ ] Protect the last edits when quitting before the draft timer fires. Offer Save, Discard and Cancel, then verify the intended contents after reopening.
- [ ] Clear the modified marker when Undo restores the saved text. Keep the conflict warning if the file changed on disk.
- [ ] Update a standalone editor’s saved file reference after a move or rename. Check Save and reopening with the same file also open in an IDE tab.
- [ ] Check two IDEs using the same language server in one project. Closing one must leave the other connected, and closing the last one should release unused workers.
- [ ] Highlight multiline Nix comments and give the effect editor WGSL highlighting. Check comment delimiters inside strings and diagnostics after an edit.
