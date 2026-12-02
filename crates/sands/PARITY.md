# lince-sands — parity

What the old Sands gave the user (`crates/interface/src/native/{sand,sand_text,effect}.rs`, `media_sand.rs`'s image and link Sands, `external_drop/worker.rs`), one line each: **built**, **changed** (with the new behaviour) or **dropped** (with the reason). Nothing here has run.

## S — the Square and its text (`src/sand.rs`)

1. S1 — a Square from the store: empty space with a border, 240 × 180. **Built.**
2. S2 — a Square is a button when it has something to do; it highlights under the pointer and takes Enter and Space. **Built.**
3. S3 — its accessible name is its own name, else "Square". **Built.**
4. S4 — a click sends the Square's event. **Changed:** the event is a named event of the user's choice (the setting `sand.event`), carrying the Square's name, heard by any component or composition.
5. S5 — a click shows or hides another Square. **Changed:** by name (`sand.toggles`), through the named event `toggle-square`, so anything may toggle a Square; every Square of that name toggles, in any workspace (the old one named one entity of the same Box).
6. S6 — a toggled Square keeps its content and its entity; hiding it takes the keyboard out of it. **Built** (the element is hidden by the Stage; nothing of it is disposed).
7. S7 — `SquareToggled` after a toggle. **Changed:** `square-shown` and `square-hidden`, with the Square's name.
8. S8 — a removed effect or a missing target does nothing. **Built** (no listener of that name).
9. S9 — hover events when the pointer enters and leaves. **Changed:** `sand-hovered-on` and `sand-hovered-off` with the Square's name, only for a Square whose setting `sand.hover` is on.
10. S10 — the keyboard focus ring on a Square reached by Tab. **Built** (Content's ring, for every focusable control).
11. S11 — the shared border and roundness of every button and field (`button_borders`, `button_roundness`). **Dropped here:** the look of controls is `lince-controls`' (`look`), the theme tokens are the workspace components'.
12. S20 — a Plain text Sand from the store: one static text area. **Built** (248 × 184; the area fills the Sand, 16 px from its edges).
13. S21 — an Editable text Sand: one editable area, "Editable text in Sand". **Built.**
14. S22 — at most 4,096 characters an area, 128 areas a Sand. **Built.**
15. S23 — static text is named "Text in Sand". **Built.**
16. S24 — an area at its own place and size inside the Sand (16, 16, 216 × 152 when added). **Built** in the model and the rows (`TextArea::rect`); the page that adds and moves areas is `sand_text_editor.rs` (chunk 5d).
17. S25 — overflow: Scroll (the area scrolls) or Grow (the area and the Sand are as tall as the text). **Built.** Changed: a growing Sand follows its text both ways (the old one only grew).
18. S26 — the areas, their settings and their text are saved with the Sand. **Built** (`sand.areas`).
19. S27 — "Wrap text": lines break at the area's width, or keep their length. **Built** (off: the area scrolls sideways). The panel that sets it is `sand_settings.rs` (chunk 5d): `sand::Store::change`.
20. S28 — "Reset". **Built** as `sand::Store::reset` (the settings the Sand was declared with, its text kept); the button is `sand_settings.rs`'s.

## M — the Image Sand, the Link Sand, dropped pictures (`src/media.rs`)

1. M1 — an Image Sand, 520 × 420. **Built.** Changed: the picture fills the Sand (no title rows), so the Sand zoomed out shows it too.
2. M2 — from the store it asks for a picture. **Changed:** "Choose an image" opens the interface's picker; the file is a grant for reading (`05u` #40), never a path.
3. M3 — the picture as large as fits, its proportions kept. **Built** (`ImageFit::Contain`).
4. M4 — PNG, JPEG, GIF and WebP, by the file's extension; anything else is refused with what is accepted. **Built.**
5. M5 — at most 64 MiB. **Built** as the fetch's limit. Waits on the backend for a picture on the web (4 MiB there).
6. M6 — a GIF shows its first frame. **Built** (Content's decoder).
7. M7 — "Opening image…", then why it cannot be shown. **Dropped for now:** Content shows a placeholder of the picture's colour until it lands and has no state to read for a failed one (see HANDOFF).
8. M8 — the picture is saved as its source and its name. **Built.**
9. M9 — a picture a Record names (`ImageSource`). **Dropped here:** Records' own views show it (`World::image_source`).
10. M20 — a Link Sand, 460 × 150: its address and "Open in browser". **Built.**
11. M21 — from the store it has no address. **Changed:** the address is a field; Enter keeps a valid one.
12. M22 — an address is HTTP or HTTPS, with a host, without credentials, at most 2,048 bytes; each fault with its sentence. **Built.**
13. M23 — "Open in browser" is usable while a lesson's gate holds (it only navigates). **Built.**
14. M24 — the address opens in the user's browser. **Built** (`open-in-browser`; the Program runs `xdg-open`, checked again there).
15. M25 — the address is saved. **Built.**
16. M30 — a dropped picture (a file, or an address ending in a picture's extension) is offered as an Image Sand, with its preview in the chooser. **Built** (`lince_component_hosts::DroppedSands`).
17. M31 — a dropped address is offered as a Link Sand. **Built.**
18. M32 — what a drop becomes is placed where it was dropped. **Built** for a drag out of an element and for another program's drag (the release's point); a link a source view opens goes to the centre of the view.
19. M33 — an address without an extension is downloaded to learn what it is (its `Content-Type`). **Dropped:** nothing is downloaded before the user chooses; such an address is offered as a Link Sand, a document or kept text.
20. M34 — a dropped 3D model (glTF, GLB, `.gcloud`) copied into the workspace's assets and placed. **Built** in the Program (`crates/interface/src/sands.rs`, `place_model`), with no new GPU-path code: the Stage imports it as it does a saved model. **Changed:** the file is read through its grant (64 MiB at most), so a glTF must hold its resources itself (a GLB, or embedded data); a model placed in a flat workspace is its card until the workspace is turned to 3D, and a line says so. A model by a link is not offered.
21. M35 — a dropped file is copied into the workspace's storage first. **Dropped:** a dropped file is read through its grant; nothing is copied.
