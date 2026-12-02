# lince-files — parity lists

What each component does, from the old modules (`crates/interface/src/native/{file_explorer,operation,command_castle,document_viewer,external_drop}`) and `01-interface-feature-description.md`. Each line is **built**, **changed** (with the new behaviour) or **dropped** (with the reason). Nothing here was run: the code compiles (`cargo check --tests`), by the owner's order of 28 November.

## File explorer (FE) — `src/explorer.rs`

| # | Behaviour | State |
| --- | --- | --- |
| FE1 | Store entry "File Explorer Castle", 560 × 700 | built |
| FE2 | Roots are added by typing a directory path ("Add root") or in the system's folder dialog ("Choose") | changed: one "Add folder" button opens the interface's picker for a folder, read and write; no path is typed (`05u` #40) |
| FE3 | At most 16 roots; a new root is open | built |
| FE4 | "×" on a root's row takes it out, with what was read under it | built |
| FE5 | "New file": a typed full path inside a root is created and opened | changed: the name (or a path of names) typed in the "Files…" panel's field, inside the selected folder, else the folder shown, else the only root |
| FE6 | "Refresh" (F5) reads everything again and says whether ignored paths show | built |
| FE7 | A label says where the explorer is ("Selected roots", or the folder) | built: "Selected folders", or root name and path |
| FE8 | "Back" (Alt+Left) returns to the folder shown before, 64 remembered | built |
| FE9 | "Up" (Alt+Up) shows the folder above; "Open folder" shows the selected folder alone | built |
| FE10 | Tree: 30 px rows, 14 px per level, ▸/▾ on folders, ↗ on links, at most 64 levels and 100,000 rows | built; a file's size and date show too (`05ae`) |
| FE11 | Grid: 150 × 76 px cells, as many as fit, ▣ folders and ▤ files | built |
| FE12 | Folders first, then by name | built |
| FE13 | A click selects; a click on a folder opens or closes it (tree) or enters it (grid); a click on a file opens it in an IDE Castle | changed: a click selects (and opens or closes a folder of the tree); a double click or Return enters a folder of the grid and opens a file, because opening places an element on the canvas. A file opens in the code editor, a PDF or EPUB in the document viewer |
| FE14 | Arrows, Home, End move the selection; Left and Right close and open a folder; Return activates | built, with Page Up and Page Down |
| FE15 | — (`05ae`: a file dragged onto the canvas or a program) | built: an entry is dragged out as its file |
| FE16 | — (`05ae`: a letter jumps to the first name starting with it) | built: letters typed within a second make one prefix |
| FE20 | "Files…" opens a panel: the selection, a field, "New folder", "Rename", "Move", "Delete…", "Undo delete" | built |
| FE21 | "New folder": the field's name inside the selected folder | built |
| FE22 | "Rename": one name; a root cannot be renamed, moved or deleted | built |
| FE23 | "Move": the full destination path | changed: `folder/name` inside the entry's root, or `/Root name/folder/name` for another root of the explorer; never over another entry |
| FE25 | "Delete…" asks, and a second press moves the entry into `.lince-trash` of its root | built |
| FE26 | "Undo delete" restores the last deletion | built |
| FE27 | One change of files at a time ("Wait for the current file operation") | built |
| FE30 | A folder lists at most 20,000 entries, four folders at a time, in batches | built: what was read so far shows every 50 ms |
| FE31 | Without "Ignored", `.gitignore`d paths, `.git` and `.lince-trash` are hidden | built |
| FE40 | "Search": paths containing the text, at most 1,000 of 100,000 visited; "Tree" returns | built; Return in the field searches too |
| FE41 | "Tree", "Grid", "Ignored" | built |
| FE50 | Folders are watched: a change on disk re-reads the folder; a focus of the window re-reads all | built for the roots and the open folders, the stale listing staying until the new one lands; no re-read on focus (the watch is event-driven, and Lince is the desktop) |
| FE51 | A rename or move of a file open in the IDE keeps the editor on it | changed: the explorer sends `file-moved` (old and new place) from the root; nothing follows it yet — an editor of the old place says its file was removed at its next save |
| FE60 | Roots, grid and "Ignored" are saved | built: a root is saved as its grant's source and name; after a restart the grant exists again only for a pinned explorer (`05u` #40), another one says the grant is gone and the folder is added again |
| FE61 | Embedded in the IDE Castle, with "Extract" | dropped here: the IDE is another workstream's (`crates/ide`) |
| FE62 | A picker for path inputs ("Browse…", "Select folder", "Cancel") | dropped: the interface's own picker replaces it (`05u` #40) |

## Operation Sand (OS) — `src/operation.rs`

The Operation over the screen (Ctrl+K) is the workspace components' palette (`crates/workspace/src/palette.rs`, parity OP). This is the Sand the store places on the canvas.

| # | Behaviour | State |
| --- | --- | --- |
| OS1 | A Sand of 520 × 40 px | built; it grows under its field while it has something to say |
| OS2–OS3 | The field's name and help | built |
| OS5 | `@prefix`: up to six Records by slug, "@slug — title" | built |
| OS6 | `/`: the commands and every shortcut's path with its help | built: what the palette lists (the Program gives the list) |
| OS7–OS9 | Suggestions and the status show while the field has the keyboard; Up and Down choose; Tab or a click completes | built |
| OS10–OS11 | Enter on `@slug` sets the quantity to zero: "Setting quantity to zero…", "@slug: quantity set to zero.", "Change not confirmed: …" | built (shown at once, confirmed by its receipt) |
| OS12 | Enter on a command runs it, or says why it cannot run now | built |
| OS13 | "Loading Records…", "No matches. …", "Enter an exact @slug or /command. …" | built |
| OS14–OS15 | Escape leaves; nothing typed is kept | built |
| OS16 | The catalogue of every Record's slug and title | built: the adapter now answers the catalogue's query (it answered neither the palette nor this before) |

## Command Castle (CC) — `src/command.rs`

| # | Behaviour | State |
| --- | --- | --- |
| CC1 | A Command Record shown as a castle | changed: a store kind "Command Castle" (620 × 640) that shows one Command; placed (the store, or the Record Castle's Command form) inside its Area of influence named "Command Castle", the castle's size, one group, as the old form sat in its Protein Area; "Cancel" on a castle that never showed a Command removes both (`interface/src/files.rs`, `placed`, `close_command`) |
| CC2 | The title and the slug are edited in place | built (the slug is written with Return) |
| CC3 | "Shell script": the Record's body, ten lines, the code face, 65,536 characters, with its save state | built |
| CC4 | "Find Command" shows another saved Command here | built: the saved Commands by title, filtered as typed |
| CC5 | … or creates one | built: "New Command" with the typed title |
| CC6 | "Working directory on this machine (~ is your home)", saved | built |
| CC7 | "Show output on Run: on/off", saved | built |
| CC8 | A Command of another Organ is read only ("Open a local Command Record…") | dropped: the new core shows the local Cell's Records |
| CC20 | "Run" starts the script; one run of the castle at a time; "Sending…", "Running on this machine" | built |
| CC22 | "Stop" on a running run; "Stop requested" | built |
| CC30–CC31 | Recent runs, newest first: time · Running / Exit n / the error · duration | built; the time is UTC (the components have no time-zone database of their own) |
| CC32 | A press on a run opens it: where it ran, its script, its output in a terminal | built: the adapter writes the run's journal into a terminal screen the castle shows; the old "Terminal" panel's Copy screen, Paste, Scroll up, Scroll down, Licenses and credits. "Paste" sends the clipboard's text (line breaks as Return, at most 1 MiB) to the run while its output is followed live (`FilesRun::CommandInput`); otherwise the panel says "This output is read-only". Typing into the screen (the old "click the terminal to type") is not back |
| CC33 | "Recent runs · 10 finished runs retained · 256 MiB output limit per run"; removing the castle keeps commands running | built |
| CC34 | Credits of the terminal | built: the castle's own "Licenses and credits" before "Show output on Run", its cards 240 high under that row (`src/credits.rs`: portable-pty and DejaVu Sans Mono, the new Terminal's list; the old also named libghostty and Wasmi, not used now); also in the Program's licences list |
| CC40 | The Command, the working directory and "Show output" are saved | built (the Command by its uid) |

## Document viewer (DV) — `src/document.rs`

| # | Behaviour | State |
| --- | --- | --- |
| DV1 | Store entry "Document Viewer Castle", 760 × 880 | built |
| DV2 | "Browse…" chooses a PDF or EPUB | built: the interface's picker, reading only |
| DV3 | A typed path or address and "Open" | changed: the field takes an https address (the backend fetches it, within its own limit); a file is chosen with "Browse…" (`05u` #40) |
| DV4 | — | built: a PDF or EPUB opened in the file explorer, or dropped, opens here |
| DV5 | "Keep offline" | not available yet (waits on the backend: the sources library is not offered to the interface) |
| DV6 | Zoom − / +, 0.5 to 2.0 by 0.25 | built; past the view's width the page scrolls sideways |
| DV7 | "Previous" / "Next": in page mode by a view's height inside the page, then to the next section | changed: always to the previous or next section (the scroll offset is the Stage's) |
| DV8 | "Scroll mode" / "Page mode" (a PDF page fitted to the view) | built |
| DV9 | "PDF page / EPUB chapter", a number and "Go" | built; Return in the field goes too |
| DV10 | The status: what is under way, what failed, else the title and "page n of m" | built |
| DV11 | A PDF is rendered at 1.5 × the width it shows at, at most 2,048 px; an EPUB is laid out narrower as the zoom grows | built |
| DV12 | Strips of 512 px, overlapping by 2, only those near the view | built: a virtual list of pictures, each fetched when it shows |
| DV20 | The reading place of each of 128 documents and the zoom are saved | built; the place is kept to the strip, not the pixel |
| DV21 | Documents up to 256 MiB | changed: up to the backend's limit for a fetched file (64 MiB today) |
| DV22 | Embedded in a Record's description | dropped here: the description is the Record components' |
| DV23 | Credits of the PDF and EPUB libraries | built: in the Program's licences list (`crates/interface/src/licences.rs`) |

## What a drop becomes (ED) — `src/drop.rs`

| # | Behaviour | State |
| --- | --- | --- |
| ED1 | A file dropped on the canvas from another program opens "Choose a Sand" | built: the Program's Stage side has the file granted for reading and Content opens the chooser |
| ED2 | While the file hovers: "Release to choose a Sand", with a live preview at the pointer | dropped: the chooser opens at the drop (nothing is read before it) |
| ED3 | The chooser: the file's name, what can show it, the choices, "Cancel"; Escape cancels | built, pinned at the top left |
| ED4 | "Display as …" once the preview is ready | built without a preview: the choice places the element |
| ED5 | The kind by extension, and why other formats are refused | built |
| ED6 | Image Sand; 3D model | not available yet: the chooser says so (their elements are the media and spaces components') |
| ED7 | Document Viewer Castle | built |
| ED8 | Plain text Sand; "Use editable text Sand" (4,096 characters) | built: plain text opens the file in the code editor (reading only: a drop is not consent to overwrite); the editable Sand is a composition of one text part |
| ED9 | A link: "Use Link Sand", "Download preview" | changed: a link to a PDF or EPUB opens in the document viewer; any link can be kept as a text Sand; the Link Sand is not available yet |
| ED10 | Dropped text (16 KiB) becomes an editable text Sand at once | built |
| ED11 | A dropped address: HTTP(S), no credentials | built |
| ED12 | One choice at a time | built |
| ED13 | A drop into a message being written goes to the message | built elsewhere: a drop over an element is that element's |
| ED14 | The element appears where the file was dropped | changed: at the centre of the view, as every addition |
