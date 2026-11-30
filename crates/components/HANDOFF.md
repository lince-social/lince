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

Left: an effect or extension editor opened on a remote Record is saved with the Record's uid only,
so after a restart it opens on this Cell's Record of that uid (none); the remote editors follow the
Organ's later changes only when they read again (after a save, or opened anew), not live.
