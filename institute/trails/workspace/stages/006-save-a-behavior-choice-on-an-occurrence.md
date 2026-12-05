# Stage 006 — handoff note (agent, 2026-12-05)

Notes beside `006-save-a-behavior-choice-on-an-occurrence.lingua`, which agents do not edit.
Branch `stage-006`, cut from `stage-005d` with `main` merged. **Nothing here was compiled or run
by the agent**: the code, the tests and the case wait for CI and the manager's run. The stage is
not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Port identity | `crates/scene/src/ids.rs` | `PortId`, a kind over a `Pid`'s 16 bytes like the others |
| Devices and models | `crates/scene/src/doc/behavior.rs`, `crates/scene/src/doc.rs` | `DefinitionKind::Device { interface }` (an `Interface`: a revision from 1 and ports by `PortId`, each with a name, a direction and a signal) and `DefinitionKind::Behavior(Box<BehaviorModel>)`: the device object it describes, the interface revision it was written for, domain, evaluator contract (named, never implemented), source version, `Provenance` (authored, imported, calibrated, reduced, derived) and `ParameterSpec`s (name, unit, min, max, default as exact decimals). A model is an immutable revision keyed like every definition: its identity is `Definition::part`, its revision its key |
| The binding | same | `Placement::behaviors: Vec<Selection>` by slot path (empty: the placement itself), each a `Behavior { model, revision, parameters }`. One op, `DocOp::Select { slot, path, from, to }`, with its guarded inverse (`inverse`, `inverses`), one field, `Field::Behavior(slot, path)`. Checks (in `apply`, `validate`, `Document::selectable`): the occurrence shows a device; the revision is in the document and is a model of that device object; written for the device's interface revision; not a restricted placeholder (an imported definition marked local-only); parameters the model takes, in name order, within range, at most 8; at most 64 selections a placement. A selected model cannot be undefined (`in_use`). Each rule depends on immutable revisions only, so an inverse can never be refused |
| Status | same | `Document::behavior`, `newest`, `models(device)` (newest revision of each model of the device, by name), `behavior_status` → `Unselected`, `Current`, `Stale { newer }` (a higher source version of the selected model is in the document: the source was updated, the selection is kept) |
| The B42 fixture | `crates/scene/src/doc/sensor.rs` | `sensor_devices()`: "Presence sensor" (ports supply, target, presence) published by a library document, requiring its two inert models "Presence in volume" (field of view 1–180°, range 0.1–10 m) and "Timed trigger" (hold 0–60 s, range); placed twice, the first selecting the first model, the second the second. `updated_presence()`: version 2 of the first model, as a source update brings it |
| Store encoding | `crates/journal/src/model/codec.rs`, `tree.rs` | Definition kinds 3 (device) and 4 (model); op tag 15 (`Select`); tags 16 and 17 for placing and removing a placement that selects something, while a placement that selects nothing keeps tags 10 and 11 and its 005c bytes; field tag 8. Placement leaves gain column 11 (selections), written only by a leaf one of whose rows selects, so a document without selections keeps every chunk, digest and revision it had |
| Laboratory | `crates/workspace/src/scene/behavior.rs`, `scene.rs`; `crates/interface/src/scene_doc/behavior.rs`, `scene_doc.rs` | "Selectable behavior" in the Scene document inspector, Showoff only, collapsed by default, built with the same `look` controls as the 005c section beside it. "Open the sensor devices" (store `showoff-behavior` in the Program's data directory); each occurrence's button and the line "{occurrence} selects {model}"; the selected occurrence's details (device, interface with its ports, model, revision, library source, provenance, evaluator contract), "Model status: …", the inert line, "Use {model}" / "Selected model {model}" (a model the document refuses shows why instead of a button), one field a parameter ("range (m), 0.1 to 10"), "Apply behavior parameters", "Undo/Redo behavior edit", "Reopen the sensor devices offline" (reads the store alone), "Update the source of the selected model". Every change is `ModelStore::accept` of one `Select` edit with a request id; undo accepts its inverse as a new edit; a selection command queued after a selection coalesces like the others |
| Driver case | `crates/interface/cases/workspace-006-behavior-choice.case`, in `BUNDLED`, tag `workspace` | The showcase end to end |

## Completion check and 02.P04 / 02.W04 cases

| Check | Covered by |
| --- | --- |
| Switch the selected descriptor, undo, save and reopen | `lince_scene::doc::behavior::tests::two_occurrences_hold_their_own_models_and_one_binding_is_edited_and_undone`; `lince_journal::model::tests::two_device_occurrences_keep_their_own_models_through_an_edit_undo_and_an_offline_reopen` (built by edits, one binding edited, crash and reopen, undo as a new edit, snapshot and reopen to the generated revision); `scene_doc::behavior::tests::one_occurrence_switches_its_model_undoes_and_reopens_offline`; the case |
| Updating the source marks the dependent selection stale | `a_newer_revision_from_the_source_marks_the_selection_stale` (scene); `a_source_update_marks_the_selection_stale_and_survives_a_reopen` (store); the Program test and the case |
| Execution begins at the functional-device stage | No evaluator exists in these crates: a model names its contract and nothing reads a selection to run it; the store test checks the edit's only change set writes the one binding field. The inspector says it in its inert line. "Zero evaluator starts" is true by construction, not counted |
| Stable object, port and model identities; source and provenance | the store test after the offline reopen (device object, its port ids, both model objects, `source` the library, version and provenance) |
| Isolated overrides | every test above checks the other occurrence is untouched |
| Missing or restricted definitions, incompatible interface revision | `missing_restricted_and_incompatible_models_are_refused` (also another device's model, a parameter out of range, a revision of another model, a part that is no device, undefining a selected model, a stale `from`) |
| Late accepted-base conflict | `a_late_selection_on_an_accepted_base_is_kept_and_the_other_occurrence_lands`: two drafts from one revision; the late edit of the same binding is kept with `Field::Behavior` and the entry that changed it; the other occurrence's binding and a move of the same placement land |
| Metadata cost | the store test asserts the binding's record is under 300 bytes; the codec test asserts a `Select` op is under 200 bytes. Nothing timed |

## Design items

- **D02.1 One store** — behavior selections are typed ops with guarded inverses in `crates/scene`,
  logged and snapshotted by `crates/journal`'s model store; no other store is involved.
- **D02.7 One command path** — the inspector's behavior edits are `Edit`s (request id, actor) through
  `ModelStore::accept`, publishing one change set each, and go through drafts and field-level
  acceptance like moves. Drawing, physics and sharing still do not subscribe (as at 005d).
- **02.T11** — the minimal definition/selection contract with two real B42 descriptors, native
  inspector controls and the typed command and save path; references, bounded payloads and source
  invalidation validated. The native *tree* control is not touched (the laboratory lists
  occurrences, as 005c's does); no evaluator, no registry of domains.

## Not done, and places unsure to compile

- Nothing touches the first store or 02.T13's paths (Save, Open, accepted edits, library). The
  session keeps the behavior state across New, Open and the bracket example with one line in each
  of those three arms of `scene_doc.rs`, beside the 005b–005d lines: expect a trivial merge there.
- With 02.T13 merged (`stage-005c-t13`), the inspector's draft conversion
  (`crates/store/src/workspace_scene/model.rs`) refuses a document holding devices, behavior
  models or selections, as it refuses assemblies, and its diff replaces a placement whose
  selections changed.
- Imports from another document (005's catalogue) do not bring models onto the one store yet; the
  library is represented by `source` and the restricted case by a local-only imported placeholder.
- One selection per occurrence (one domain); a scene or assembly default resolved against
  occurrence overrides is stage 07's.
- Unsure: `placed.clone().any(..)` on the leaf iterator in `tree.rs`; `Some(&**model)` for the boxed
  model; the closures in `scene_doc/behavior.rs` that read `doc` before `record(s, …)` borrows the
  session mutably; the case's field names with parentheses and commas, and whether the opened
  section fits the 1920 × 2000 output.
