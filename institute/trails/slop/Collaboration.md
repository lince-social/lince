# Collaborative editing

- [ ] Publish the local selection in Record titles and descriptions through `CollabPresence`. Check that two editors see each other’s caret and selection across multibyte text, deletion and reconnection.
- [ ] Subscribe to cursors when a Record opens for reading. Release the subscription when its last view closes and check that stale marks disappear without a local edit.
- [ ] Rebase incoming changes over unsent keystrokes. Cover a remote edit between opening a field and typing the first character, overlapping edits and Undo on both clients. Compare the text and cursor positions after reopening.
- [ ] Support signed journal entries for authenticated remote edits. Verify that replay respects the issuing Organ, revocation and duplicate delivery.
