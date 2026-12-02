# The IDE: parity with the product's IDE Castle

From `crates/interface/src/native/ide.rs` and `ide/*` (17 files), its tests and `ide/info.txt`.
Each line is **built**, **changed** (built another way, with the reason) or **left** (not built,
with what it waits on). Where the code is: `lince-ide` (the component), `components/src/editor.rs`
(the code editor, E), `interface/src/ide.rs` (P) and `interface/src/adapter/ide.rs` (A).

## The castle
1. Built — "IDE Castle" in the store, 1,120 × 800 (P, `store::KINDS`).
2. Built — a toolbar: Open…, Save, Save as…, Undo, Redo, Refresh, Close tab, Discard…, Recover drafts, Find, Complete, Format; Search files, Settings, Language tools, Info.
3. Changed — the project's folders are a tree of the IDE's own (add, remove, open and close folders, a file opens in a tab), listed through a run (A). The product embedded the File Explorer; the new explorer (`lince-files`) sends "open-file" from the root with no sender, and the Program answers it with an editor of its own, so it cannot be hosted yet. Changes of files (new, rename, delete) are the File Explorer's.
4. Built — the 6 px accent divider resizes the embedded Explorer between 180 and 600 px when dragged (Content's held press, `World::on_held`); the width is saved with the IDE (`ide.sidebar`). The embedded Explorer's "Extract" places a File Explorer Castle with its folders at the centre of the view (`explorer::EXTRACT`).
5. Built — a status line; every refusal says why.
6. Built — saved with the workspace: folders, tabs, the tab that shows, ignored files, autosave, each language's commands (P). Changed — a tab's caret is kept while its document is open, not across restarts; grants come back after a restart only where the Program keeps them, and a tab whose grant is gone says so.
7. Built — the tutorial's operations "save a file" and "inspect the language tools" are reported and may be forbidden.

## Files and tabs
8. Changed — Open… asks the interface's picker (`05u` #40): a file is reached through its grant, never a path (the product used the system's file dialog).
9. Built — at most 16 tabs; a press shows a tab, "×" closes it; Ctrl+Tab and Ctrl+Shift+Tab go round; a file already open is shown, not opened twice.
10. Built — a file shown in two IDEs or in an editor of its own is one text and one history (E's documents).
11. Changed — the limit is the editor's 64 MiB per file (the product: 16 MiB per file, 32 files and 64 MiB per session); a file that is not UTF-8 is refused with a line (the product showed a read-only preview).
12. Built — a tab with unsaved edits is marked "•".

## Editing (E)
13. Built — the code editor: caret, selection, word moves, clipboard, undo and redo, page keys, the input method.
14. Built — colours for the product's ten languages in three families (Rust; the C family; `#`-comment languages).
15. Built — Tab and Shift+Tab indent and outdent the selected lines, as one undo step.
16. Left — the gutter of line numbers: Content's code view has none. "Go to line" and the diagnostics name lines.

## Find (E)
17. Built — Ctrl+F: find as typed, the count, Enter and F3 next, Shift+Enter and Shift+F3 previous, Escape back to the text.
18. Built — "Match case" and "Whole word".
19. Built — Ctrl+H: Replace (the selected match, then the next) and Replace all (one undo step).
20. Built — Ctrl+G: go to a line.
21. Changed — match case and whole word belong to each find bar and are not saved (the product kept them in the castle's settings).

## Saving and the disk
22. Built — Save and Ctrl+S, guarded: a file that changed on disk is not overwritten.
23. Changed — Save as… (Ctrl+Shift+S) asks the picker for a new file (a grant to create one name); the document and its tab become that file's. It never replaces an existing file, so the product's "Replace file?" question is gone.
24. Built — autosave: off, 2 s or 5 s after the last edit; never while a save is under way or in conflict.
25. Built — files in tabs are watched; a file changed on disk is read again when it has no unsaved edits. Refresh does it by hand.
26. Changed — with unsaved edits a changed file is a conflict: "Review disk", "Keep local version", "Use disk version". The product first merged changes that did not overlap (Loro); the new editor's text is a rope with no merge base, so every change under unsaved edits is the user's choice.
27. Built — Close tab and Ctrl+W ask "Save changes before closing?": Save and close, Discard changes, Cancel. Discard… drops a file's edits on a second press.
28. Built — recovery drafts: a file's unsaved text is kept beside the workspace two seconds after its last edit (A: `<data>/ide-drafts/`, owner-only, at most 16 MiB a draft) and dropped when the file holds the edits or they are discarded. At start the IDE says how many an earlier run left; "Recover drafts" opens each in its file's tab and puts the text there as one undo step once the file was read. Changed — a draft is kept by the place it was edited through: where that grant is gone after a restart the tab holds the draft alone and "Save as…" gives it a new file (the product reopened the path). Changed — nothing asks at exit: a quit loses at most the last two seconds of typing.

## The project's search
29. Built — Ctrl+Shift+F or "Search files": the lines on disk that hold the needle, in every folder of the project, with match case, whole word and the ignored files; a press opens the file at the match; "partial results" when there are more (A).
30. Changed — always there (the product had a setting to turn it on).

## Language tools
31. Built — per language, three commands as JSON lists (server, formatter, linter), starting from the usual programs; kept as that language's settings when used.
32. Built — Connect / Restart and Disconnect; at most four servers per IDE; one server per language and project (A).
33. Built — diagnostics: the lines marked in the text, listed in the panel, a press goes to the line.
34. Built — Ctrl+Space or "Complete": the server's completions as a row of choices; a choice is applied only to the text it was asked about.
35. Built — Ctrl+Shift+I or "Format": the server when it formats, else the formatter; "Format with command"; one undo step.
36. Built — "Run linter" shows what the linter writes.
37. Built — the tools take files up to 2 MiB; an answer for an older text is dropped and says so.
38. Built — the Info panel (`info.txt`, written for the new IDE).
39. Built — the castle's own "Licenses and credits" after "Info" (`src/credits.rs`, the old list without Bevy, the file dialog, Lato and the CJK face), its cards 240 high under the toolbar; the same libraries are also in the Program's list (`interface/src/licences.rs`).

## Files changed elsewhere
40. Built — a file or folder moved or renamed in the file explorer: the tabs at or under it follow, with their unsaved edits, history and caret (P hears the Program's "source-moved"; E's `moved`). The product reserved the path before the change and refused it while a save was under way; here the move is not the IDE's to refuse.
41. Left — deleting a file that is open with unsaved edits: the product refused the deletion; the new explorer does not ask. The tab stays with its text, its next save says the file is gone, and "Save as…" keeps the text.
