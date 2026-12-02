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

- **1 December: the remote editors follow the Organ live, as the old ones did.** The old effect
  editor subscribed to the Record in its Organ (`shader_effects/feeds.rs` at `51684cbe`), the old
  Record view was a Protein Area on that Organ's Record (`full_record::open`), the old Extension
  Editor read the Record's extensions again every 3 s (`record_extensions/feeds.rs`). Now
  (`remote_cards.rs`): a Record view of a published Record (its `record {id}` query, also the
  edit panel's "Record properties") is answered from the board's own feed, never this Cell — its
  cells already follow each publication, a withdrawn Record shows as unavailable, a view restored
  before any board reads that Organ waits for one (`remote_cards::watch`, from `records::declare`).
  The feed carries only the board's fields, and the Organ republishes only when they change, so
  what the feed cannot show is followed per open editor, as the old: the effect editor follows the
  Record's `lince.wgsl` extension and quantity (`FollowProtein`, the read it made once before, kept
  open; ended with the editor), the Extension Editor follows the Record's extension values
  (`lince.extension-values`) and each change has the Program read the schemas again (`Resync` of
  `Computed::RemoteExtensions`, `Query::remote`). Subscriptions the Organ answers on change only;
  nothing polls. Also fixed: the effect read asked for the extension without listing it among the
  fields, so the Organ's row never carried it (every remote effect read as absent). Tests:
  `remote_cards::tests::a_remote_records_view_and_extension_editor_follow_its_organ`,
  `a_remote_card_offers_its_organs_effect_and_extensions`,
  `a_restored_effect_editor_reads_its_organs_record_before_any_board_publishes_it`. Left: a Record
  view shows the fields the board's feed carries (the old view read the whole Record); schema
  definitions changed in the Organ show when the values change or the editor reopens (the old poll
  caught them within 3 s).
