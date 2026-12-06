# Stage 036 — handoff note (agent, 2026-12-05)

Notes beside `036-customize-one-characters-appearance.lingua`, which agents do not edit. The
stage is **not passed**: the code was written without compiling or running it (the swarm's rule;
CI compiles), so nothing below is measured or observed yet.

## What was built

The bounded appearance subset of 07.T09 on the one store, with D07.4's variants:

| Item | Where | Notes |
| --- | --- | --- |
| The supplied character | `crates/scene/src/doc/character.rs`: `Starter`, `supplied`, `starter_character` | Defined in code, fixed identities (the same revisions in every process and after a reopen). "Starter character" is an assembly: a body, four anchors parented to it (Head, Torso, Back, Hip: the rig's attachment points), and three worn items on anchors: Jacket (requires Cotton), Hair, Shoulder bag (requires Leather). Materials are material-kind definitions. Placed twice, a metre apart. |
| Declared editable parameters | `declared` | Per worn item: the materials it may take, its size range (the uniform scale of its slot's pose), the anchors it may attach to. Jacket: Cotton/Wool/Denim, 0.9–1.2, Torso. Hair: no material, 0.8–1.3, Head. Bag: Leather/Canvas, 0.8–1.25, Back/Hip. A value outside the declaration is refused (`AppearanceError`), never fitted. |
| Variants (D07.4) | `variant_key`, `operations`, `customize`, `orphans` | A change makes an occurrence-level variant: a new revision of the same object that requires its source. Its key hashes (FNV-1a, two passes, into the source's time slot of a v7 `Pid`) the source revision and the operation list: the copy's difference from the shared definition, one change per item and parameter, sorted, a change back to the supplied value removing it. Identical variants merge (same key, no second `Define`); a copy changed back uses the shared definition; the edit that leaves a variant unused removes it (orphans collected, garment variants after the character variant). A changed material gives the garment its own variant the same way ("Jacket in Wool"). |
| One store | ordinary `DocOp`s | `Define` (variant, garment variant), `Remove` + `Place` of the copy with the new definition (pose, parent, Record, overrides kept), `Undefine` of orphans: one edit through `ModelStore::accept`. No codec, tree or `DocOp` change. Undo is the edit's inverse accepted as a new edit. |
| Compare and inspect | `look`, `describe`, `differences`, `shared_unchanged`, `variants` | Each copy's look item by item, the parameters in which two copies differ, whether every supplied definition is as supplied. A missing item shows the cheap fallback ("… unavailable: the plain body is shown"). |

## Showoff entry

`crates/interface/src/character_appearance.rs`, the "Supplied character" section of the edit
panel's Workspaces tab (hosted through `lince_component_hosts::CharacterAppearancePage`, installed
in `window.rs` beside the scene inspector; visible in the Showoff and every workspace, an ordinary
section like Scale route). "Open the supplied character" makes a new store in the Program's data
directory (`showoff-character`); copies, worn items, declared materials ("Use material Wool"),
size field ("Size (×)", "Apply size to selected item"), anchors ("Attach to Hip", only where more
than one is declared), undo/redo, reopen. Under them: each copy's look, "The two copies differ
in: …", and "Shared definition Starter character: unchanged, as supplied · N variant definitions
in the store". Every command runs as a `World::job` with the store.

Driver case `crates/interface/cases/workspace-036-character-appearance.case` (tag `workspace`,
registered in `BUNDLED`): open, copy 1's jacket in wool, compare, reopen, compare again, copy 2's
bag to the hip, a refused size, undo.

## Tests (not run)

- `lince-scene` `doc::character::tests`: the fixture is valid with fixed identities;
  `a_garment_changed_on_one_copy_makes_a_variant_and_leaves_the_shared_definition` (the completion
  check on the document: variant addressed by source and ops, shared definition equal to the
  supplied one, looks differ in "Jacket material", inverses restore the document);
  `identical_variants_merge_and_orphans_are_collected`; `size_and_attachment_follow_the_declaration`
  (incompatible material/anchor, out-of-range and NaN size, undeclared slot refused; two ops on
  one variant; the first variant collected); `a_missing_item_falls_back_to_the_plain_body`.
- `lince-journal` `model::tests::a_garment_changed_on_one_copy_saves_and_reopens_with_the_shared_definition_unchanged`
  (the completion check on the store, through a simulated process crash and reopen).
- `lince-interface` `character_appearance::tests::a_garment_of_one_copy_changes_saves_reopens_and_compares`
  (the section's commands on a real store in a temporary directory).

## Replay

```bash
cargo test -p lince-scene character
cargo test -p lince-journal a_garment_changed_on_one_copy
cargo test -p lince-interface character_appearance
cargo xtask workspace showcase <new-directory>   # runs the workspace cases, this one included
```

## Remaining limits

- Nothing compiled, run or measured.
- No geometry, skinning or drawing: the character is definitions and poses; the look is read as
  text. Fit and clipping feedback, the stage 11 rebind/repair path, per-visitor appearance
  budgets, unique-asset reuse and upload metering (07.W04's measures) are not here.
- Variant identity is a 74-bit hash in a `RevisionId`, not a stored address; the address is
  recomputed from the document (`operations`), which holds only for the declared parameters.
- Re-placing a copy is `Remove` + `Place`: a copy that is a frame parent or linked to a canvas
  item is refused (`InUse`); a dedicated redefine op would lift that.
- `customize` clones the document once to find orphans; fine for the fixture, not for large
  documents.
