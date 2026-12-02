# lince-sands — hand-off

The Sands on the content core (the Sands workstream, round 1, 28 November): the Square, the Plain text and Editable text Sands, the Image Sand, the Link Sand, and their part of what a drop becomes. What each does is `PARITY.md`. Built by `crates/components/PORTING.md`; the crate depends on `lince-content` and `lince-controls` only.

**Nothing here has run.** By the owner's order of 28 November the code was only compiled (`cargo check --tests`): this crate, `lince-files` and `lince-component-hosts` on the shared tree; `lince-interface` from a clean snapshot of the commit's tree (the shared tree did not compile in other workstreams' crates while this was written), where the one error left was the last commit's own unused `workspace::keep_settings`, not in these files. The tests beside the code were never run. Run them first.

## State

- Commit `2bf86a2c`: the crate, the Program's side, the drop chooser's hand-over, the hunks in the shared files.
- `.agents/port-chunks.md`: `sand.rs`, `sand_text.rs`, `effect.rs` and `external_drop/worker.rs` are ticked. `layout/engine.rs` is not (the design note below). `sand_settings.rs` and `sand_text_editor.rs` (chunk 5d) were not touched; what they need is in its own section below.

## What is where

| Part | Files |
| --- | --- |
| The Square and its text areas | `src/sand.rs`: `SandDef`, `TextArea`, `Store` (kept state, `change`, `reset`, `version`), the named events |
| The Image Sand, the Link Sand, a dropped picture's preview | `src/media.rs` |
| Installed and declared | `src/lib.rs`: `Sands::install`, `Sands::declare(w, item, Kind)`, `settings`, `version`, `squares`, `close` |
| The Program's side | `crates/interface/src/sands.rs`: kinds `sands.square`, `sands.text`, `sands.editable`, `sands.image`, `sands.link`; their saved settings; the Sands' share of `place-dropped` (a picture, a link, a 3D model); `open-in-browser`; the point of an outside drop |
| The drop chooser's hand-over | `crates/files/src/drop.rs` (main's one-off): `Choice::Link`, `PlaceDropped::at`, `offers(what, sands, models)`, the hosted preview; `crates/component-hosts`: `DroppedSands`, `DroppedModels` |
| Hunks in shared files | `crates/interface/src/store.rs` (five `KINDS`, one `COMPONENTS`, `add_at`), `adding.rs` (`Job::Add`'s point, `Adder::send_at`, `Adder::drop_point`, the point posted before a drop's data), `programs.rs` (`drop_at`, `take_drop_at`), `files.rs` (the point passed on; dropped text made by `sands::text_sand`), `window.rs` (the install line), `main.rs`, both `Cargo.toml`s, `Cargo.lock` |

No adapter file was needed (`crates/interface/src/adapter/sands.rs` does not exist): a picture's bytes come through the adapter's ordinary fetch (a grant's source or an address), and no Sand reads a Record. No field id of 580–619 is used.

## How it works

- **One component for the Square and both text Sands.** A Sand is a Square with text areas (`SandDef::areas`); the three store kinds differ in their starting settings only (`sands::starting_settings`). An area fills the Sand or has its own place (`TextArea::rect`), wraps or not, scrolls or grows.
- **Rows are built from the kept settings inside one effect** that reads `Kept::shape`: `sand::Store::change` cleans and keeps new settings and marks it, so the rows are built again; typing only updates the kept text (an effect per editable area reads `World::field_value`).
- **Named events drive Squares** (`sand.rs`, the table at its top): a Square's own event, `toggle-square`, `square-shown`, `square-hidden`, `sand-hovered-on`, `sand-hovered-off`, all sent from the root with an `Arc<str>` payload (a name). A Square listens for `toggle-square` in its kept scope from the moment it is declared, so one never built is toggled too. Shown or hidden is the Stage's (`World::set_visible`), runtime state, not saved: after a restart every Square is shown.
- **Saving costs a comparison a turn.** `Sands::version(item)` counts every change of what an item saves; the Program's reader (`sands::declare`) gives back the settings it made last until that count moves.
- **A drop's point.** A drag out of an element carries it (`ShellEvent::Dropped::at`). For another program's drag the Stage's release (`ProgramEv::DragRelease::world`) is kept in `Programs::drop_at`; when the drop's data or file gesture is handed on, `adding.rs` posts the point to Content first (`sands::outside_drop_at`), and `files.rs` takes it when it opens the chooser or places text. The chooser keeps it (`drop::Chooser::at`) and sends it with the choice (`PlaceDropped::at`); `store::add_at` places the item there (`Adder::send_at`).
- **A dropped 3D model** needs no new GPU-path code: the Stage already imports `<data>/assets/<32-hex id>/source.{gltf,glb,gcloud}` for a placement of `Content::Model` or `Content::Splat` with a `Spatial::Instance` record (`world3d.rs`, P-47), and an addition carries such records (`adding::World3d`, P-83). `sands::place_model` reads the granted file (`World::fetch`, 64 MiB at most), checks and writes it under a new id on a worker (`store_model`), and adds the placement with its record at the drop's point (`add_model`). `lince_component_hosts::DroppedModels` tells the chooser to offer it.
- **The chooser and the Sands never depend on each other.** The chooser looks up `lince_component_hosts::DroppedSands` (the Program installs it in `sands::install`): installed, it shows a dropped picture's preview and offers the Image Sand and the Link Sand. The Program places them: `sands.rs` hears `place-dropped` beside `files.rs` and takes the picture and link cases, which `files.rs` leaves.

## For `sand_settings.rs` and `sand_text_editor.rs` (chunk 5d, not taken)

Everything those panels set is already in the model and built by the rows; they need controls only:
- Read a Sand's settings with `sands.squares().settings(w, item)`; change them with `sands.squares().change(w, item, |def| ..)` (cleaned, kept, rows built again, saved).
- "Wrap text": `TextArea::wrap`. "Overflow": `TextArea::overflow` (`Scroll` or `Grow`). "Reset": `sands.squares().reset(w, item)` (the settings the Sand was declared with; its text stays).
- The text page: "Add static text" and "Add editable text" push `TextArea::placed(editable)` (16, 16, 216 × 152; at most `MAX_AREAS`); an area's position and size are `TextArea::rect`; a static area's text is `TextArea::text`.
- A Square's name, event, toggle target and hover events: `SandDef::{name, event, toggles, hover}`. No panel sets them yet, so today a Square from the store is empty space; the settings are read from the saved scene (`sand.name`, `sand.event`, `sand.toggles`, `sand.hover`).
- The Program reaches the Sands through `World::ext::<sands::Installed>()` (`installed.sands`).

## Not done, in the order to take it

1. **Run the tests** of this crate, of `crates/interface/src/sands.rs` and the changed ones of `crates/files/src/drop.rs`.
2. **Try each Sand once in `lince-interface`.** Most likely to need a correction, because they could not be seen: a text area as a scroll container at a free position (`sand::area`: `NodeKind::Scroll` under a `Dir::Free` frame, `Fill` on both axes); a growing Sand's height following its text; an unwrapped area scrolling sideways; the picture filling the Image Sand and its summary; a hidden Square (`Visible::Shown(false)` on a canvas item) coming back.
3. **Try a dropped 3D model** (`sands::place_model`), in a 3D workspace and in a flat one. Unseen: what the importer does with a GLB that passes the magic check and is still broken (the Program checks only the magic, and a glTF's JSON and that its buffers and images are embedded); the card a model is in a flat workspace; the starting scale (100 units a metre, the scene's default). An asset written for an addition the Stage then refuses stays in the asset folder (nothing collects unused assets yet).
4. **`layout/engine.rs`: a Sand as a container laying out other canvas items** — not built; the design note is below.
5. **A picture that cannot be shown** says nothing (PARITY M7): `World::image_source` keeps the fetch's error to itself. A tracked reader of a picture's state in Content (`Entry::error`) would let the Image Sand say "the grant is gone, choose the picture again" — the usual case after a restart, since only a pinned element's grant is restored.
6. **A link a source view opens** (`open-link`, Insight) goes through the chooser to the centre of the view: it has no drop point.

## Design note: a Sand as a container (`layout/engine.rs`)

What the old engine gave: a Sand whose `LayoutBox` rules lay out the canvas items inside it — Free, Row, Column or Grid; each member Fixed, Fit or Fill on each axis with min and max; padding and gap; overflow Clip or Scroll; containers nested to depth 8; text areas taking part with their own rules.

Positions are the Stage's and Content never sends one. What exists:
- inside one element, Content's layout already has exactly these terms (`style::Dir::{Free, Row, Column, Grid}`, `Sizing::{Fixed, Fit, Fill}`, `Overflow::{Clip, Scroll}`): a Sand's own text areas use it (`sand::area`);
- between elements, the Stage arranges the members an owner *spawned* (`World::spawn` and `arrange`: grid, groups, graph, anchored) and tiles a workspace (columns, row, column, grid, tiles by weight or px; `crates/stage/HANDOFF.md`, "Arrangement on the Stage (C2)").

What is missing is a container of *authored* placements. It is the Stage's to build (shell: `crates/wire`, `crates/stage/src/shell`), with no new GPU path if a member is clipped with the clip the Stage already gives a tile or a preview:
1. **Membership in the saved scene**: a placement names its container (a field beside `Content::Member`'s owner, or a group with a layout), restored by `adding::place_with` as `bind_member` is.
2. **An arrangement for it**: `Arrangement::Container { dir, padding, gap, overflow }` with each member's rules (`[Sizing; 2]`, min, max), solved on the Stage thread when a member's size or the container's changes; the solver is Content's layout arithmetic over boxes (pure, reusable as it is). A `Fit` container's size is its members'; nested containers solve inside out, depth 8 at most.
3. **Clip and Scroll**: members are cut by the container's box; Scroll is a Stage-owned offset, as an element's scroll node is.
4. **Here**: `SandDef` gains `layout: Option<Rules>` saved as `sand.layout`; `sand::build` sends the arrangement (`World::arrange`) and the edit panel's layout page sets the rules through `sand::Store::change`.

Ask `main` for the wire type and the Stage part first; this crate's part is small once they exist.

**Built on 28 November by the shell's agent, outside this crate** (stage DS-123; code only, never compiled): `lince_wire::container::LayoutRules`, the Stage's `shell/containers.rs` (membership, the solver, placing, a dragged container carrying its members), the Program's `crates/interface/src/containers.rs` (the rules and the enclosing item saved as the placement's settings `layout.rules` and `layout.parent`, restored when a store item is declared) and the Layout panel's container rows (`crates/workspace/src/layout_container.rs`). It differs from points 1, 2 and 4 above: any saved element can hold others, the rules are settings of the placement and not of `SandDef`, and nothing in this crate changed. Point 3 is not built: overflow is saved and every member shows whole.

## Waits on the backend

- **A picture on the web over 4 MiB**: `engine::fetch_bytes` stops a remote source at 4 MiB (`REMOTE_LIMIT`); the old Image Sand read 64 MiB.
- **A file's grant after a restart**: only a pinned element's grant is restored (`grants.rs`, P-39); an Image Sand of a file on the canvas shows its placeholder until the picture is chosen again.

## Build

```
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-sands CARGO_BUILD_JOBS=2 \
  .agents/reports/interface-architecture/tools/cargo-guarded.sh elements check -p lince-sands --tests
```

and, with `RUSTC_WORKSPACE_WRAPPER=$PWD/.agents/reports/interface-architecture/tools/lince-rustc-wrapper.sh`, the same with `-p lince-interface --bins --tests` (it builds into `target/next-backend`, 07 §3).

## The settings panel and the text page (28 November, by Elements; written, never compiled)

`src/settings.rs`: `settings::panel(w, parent, &store, item)` builds a Sand's settings under a parent another component gives — a Square's name, click event, toggle target and hover events; "Text inside this Sand" with "Add static text", "Add editable text", each area's "Wrap text", "Overflow", position, size, a static area's text and "Remove text area"; "Reset". The Program installs it as `lince_component_hosts::SandSettings` (`crates/interface/src/sands.rs`), and the workspace components' Item controls show it for the selected element. `sand_settings.rs` and `sand_text_editor.rs` are ticked.
