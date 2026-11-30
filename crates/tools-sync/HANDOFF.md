# lince-tools-sync — hand-off

The sharing Castles on the content core (Sync, Access Control, Transfer, Organ, Location and the
rest), each a `Panel` page; their Program side is `crates/interface/src/adapter/sync*` and
`crates/interface/src/sync.rs`.

## Organ Castle (final parity round, 29 November)

The old tabbed panel (`native/organ_castle*` at `51684cbe`): `organ.rs` mounts "Organ", the tabs
(Local settings, Organs, Nearby, Add contact, My devices, Mail, Discovery, Public profile),
"Reconnect" and one "Licenses and credits" (the old showed two, review item 4), the 14 px status,
then the chosen tab's page, scrolling under them (the frame padding 10, gap 8, as
`sand_panel::frame`). "Organs" shows first.

- The data is the old Castle's own four subscriptions, already in the Organs page's snapshot
  (`adapter/sync/organ.rs::snapshot`: "organs" with contacts and conversations, "pairing" with
  `lince.pairing` — the pairing code, "roster" with `lince.roster` — the identity key, "nearby").
  The previous note that the pairing code and owner identity were "not in the data" was wrong:
  nothing in the backend changed.
- `organ/pages.rs`: Organs (the list, "Reload selected Organ", the identity line, "Compare or
  recover Organ owner identity" — a Trust Castle placed, as Transfer's "Trust and contact paths",
  the pairing code wrapping at "|", "Copy code", the QR made here from the code, black on white at
  its own size up to 400 px; a contact's old controls, the local note, or "Save Organ" / "Delete
  Organ"; File Sync), Nearby, Add contact, My devices, Mail — the old forms through
  `organ/forms.rs` (14 px caption over the captioned editor, choices captioned with the chosen
  value, the answer above the button, questions with Confirm / Cancel).
- Local settings: the Configuration panel, built by the Program for this Castle's item
  (`organ::LocalSettings`, installed in `crates/interface/src/sync.rs`), then the rebuild's Organ
  switch ("Switch to Organ", "Inspect this Organ").
- Discovery and Public profile keep the rebuild's schema-driven request forms under the old
  intro lines (the old social pages, `organ_castle/social*`, are not rebuilt).
- Paths are grants only: File Sync's directory is a folder chosen with the picker, the root key's
  files and QR images likewise; the Program keeps a saved directory when none is chosen.
- The Program's allowlist (`GROUPS`) has an "Organ pages" group for the old pages' actions;
  `allowed` keeps the general ones to what the pages did (an Organ Record's text or deletion, an
  Organ's File Sync, `lince.karma-runtime`).
- Practice steps (`crates/interface/src/instinct.rs`) name the old controls: "Add known contact",
  "Refresh device status and waiting visitors", "Refresh outgoing mail".

Left: drafts typed in a page go when another tab is chosen (pages are built when shown); the old
social pages; "Shared workspaces" connects to the contact's catalogue rather than opening the old
workspace list.
