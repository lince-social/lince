# lince-components — hand-off

## Kanban reading another Organ (parity round, 29 November)

A board whose source Area reads another Organ shows that Organ's Records as the same Record cards
(`crates/interface/src/canvas_host/kanban/remote_cards.rs`, the Program side).

- **"Record actions" on a remote card**, as the old card on another Organ's Record
  (`protein_area/rows.rs` at `51684cbe`): "WGSL effect…" and "Extensions…"
  (`protein::remote_card_actions`); "Simulate" stays a local Record's only, as the old.
  - "WGSL effect…" opens the effect editor on that Record. It reads the Record's `lince.wgsl`
    extension and quantity from its Organ through the Organ connection (`remote_cards::effect`,
    a Protein read of that one Record) and again after each save; its save (`save-effect`) is let
    through to the Program, which saves the program in that Organ (`adapter::effects::effect_save`:
    the Organ's current extension, the program replaced, `SetExtension` over the session).
  - "Extensions…" opens the Extension Editor on that Record: its schemas are inspected in that
    Organ (`Computed::RemoteExtensions`, the engine's `RecordExtensions::Inspect` over the session;
    the schemas' ids scoped to the Organ, each pair named `ext:<organ>/<record>:<schema>`), and an
    applied draft goes back to it (`RecordExtensions::Apply`), then its schemas are read again.
  - No backend change: both use the engine's existing actions over the existing Organ session.
  - Test: `canvas_host::kanban::remote_cards::tests::a_remote_card_offers_its_organs_effect_and_extensions`
    (a fake Organ connection). Not photographed: no second Organ in a capture.
- **A column's entry rules on a remote Record are refused, as the old.** The old interface never
  sent them to the other Organ: `area_mutation::preview` armed an Area's property changes only
  when its matching filter's source was this Cell (or a practice Cell it owns), and its changes went
  only to the local or practice Cell (`practice_cells::send`); a column of a board reading an Organ
  matched with that Organ as its source, so its rules stayed inactive.

- **Final sweep (30 November): the remote editors come back on the remote Record.** An effect
  editor, an Extension Editor or a Record view opened on another Organ's Record is saved with its
  Organ beside the uid (`effect.organ`, `record.organ`); a later run declares it on that Organ's
  Record (the adapter's map scoped to "organ/…"), never on this Cell's Record of that uid, and
  never as a practice Cell (a save that named the Organ as `practice.cell` reads the same:
  `practice::item_source_of` ignores "organ/…"). A restored effect editor reads that Organ's
  effect itself before any board publishes the Record (`remote_cards::effect` asked by the
  editor's item). Tests: `effect_editor::tests::an_editor_of_another_organs_record_comes_back_on_that_organs_record`,
  `records::tests::another_organs_record_comes_back_by_its_organ_never_as_a_practice_cell`,
  `remote_cards::tests::a_restored_effect_editor_reads_its_organs_record_before_any_board_publishes_it`.

Left: the remote editors follow the Organ's later changes only when they read again (after a save,
or opened anew), not live.
