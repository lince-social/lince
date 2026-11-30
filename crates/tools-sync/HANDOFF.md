# lince-tools-sync — hand-off

The sharing Castles on the content core (Sync, Access Control, Transfer, Organ, Location and the
rest), each a `Panel` page; their Program side is `crates/interface/src/adapter/sync*` and
`crates/interface/src/sync.rs`.

## Organ Castle (final parity round, 29 November)

The old tabbed panel (`native/organ_castle*` at `51684cbe`): `organ.rs` mounts "Organ", the tabs
(Local settings, Organs, Nearby, Add contact, My devices, Mail, Discovery, Public profile),
"Reconnect" and one "Licenses and credits" (the old showed two, review item 4), the 14 px status,
then the chosen tab's page, scrolling under them (the frame padding 10, gap 8, as
`sand_panel::frame`), and the credits opening under the page. "Organs" shows first. Text typed in
a page's own editors is kept when another page is shown (taken when a tab is pressed, put back
when the page is built again: nothing per keystroke).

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
  (`organ::LocalSettings`, installed in `crates/interface/src/sync.rs`), filling the page (it
  scrolls its own pages: inside another scroll its clipped boxes drew past the Castle, as
  Content keeps only the nearest clip). The rebuild's Organ switch ("Switch to Organ", "Inspect
  this Organ") is at the end of the Organs page.
- Discovery and Public profile (`organ/discovery.rs`): the old `social::populate`, `compose` and
  `profile` forms (refresh, requests, the announcement draft, inspect a server, reset the private
  keys, prepare from a Record, search; the profile image, the profile fields with their
  confirmation, reload, change authority, withdraw). An answer shows a saved draft or the saved
  posts as announcement forms and the saved profile as its form (the old `social::result` for
  those); the actions an answer offers open the Cell's published request form for them under it
  (`reviewed`).
- Paths are grants only: File Sync's directory is a folder chosen with the picker, the root key's
  files and QR images likewise; the Program keeps a saved directory when none is chosen.
- The Program's allowlist (`GROUPS`) has an "Organ pages" group for the old pages' actions;
  `allowed` keeps the general ones to what the pages did (an Organ Record's text or deletion, an
  Organ's File Sync, `lince.karma-runtime`).
- Practice steps (`crates/interface/src/instinct.rs`) name the old controls: "Add known contact",
  "Refresh device status and waiting visitors", "Refresh outgoing mail".

- The social answers' own views (`organ/answers.rs`, the old `social::result` and `social/*`): a
  social form's answer shows only as its view (no longer the answer's JSON and "Review …" buttons
  opening the Cell's generic request forms): a retained Message's delivery (resend / resume), saved
  searches (each filter's editor and its actions), reports (preview, my work, the operator's
  inbox), hidden targets and removed listings, the service's health (text only), contact search,
  gossip, remembered servers (a new one, the Institute helper, each one with its QR, browse and
  search), an inspected server, private requests (unreadable copies, each conversation's
  messages, its location invitation, reply, reveal, connect and decisions, blocked identities),
  My posts with the service's pages and roles and each post's publication forms and jobs, a
  publication preview, a saved announcement, search results (conflicts, each announcement's hide,
  report, introduction, profile and approximate route, where it was cached), a prepared image, a
  public image (its bytes checked against their hash, shown up to 512 px wide) and a fetched
  profile with its claim cards. The remembered servers of the newest "servers" answer start the
  search, mailbox and publication forms (`Panel::servers`, the old `ServerChoices`).
- The Public profile's signed claims editor (the old `profile_claims::editor`): the draft's
  snapshots with "Remove claim from profile draft", "Choose retained public claim snapshots"
  (the existing `Command::Claims`, no backend change) with "Select this public snapshot for profile
  review" (one per claim series, at most four), "More retained claim snapshots"; the save signs
  the chosen ones; its confirmation lists them, the chosen hosts and the public-details warning.
- Forms the old greyed out (`disable_edit_form`: where the answer says this device or login cannot
  edit, `can_edit` / `can_manage_services` / `can_rotate`) do nothing and are announced as
  unavailable. The old drew them unchanged (`InteractionDisabled` had no look of its own), so they
  look the same here.
- Test: `organ::answers::tests` (the claim caption and confirmation, delivery stages). Picture:
  `new/organ/16-my-posts-answer` (Discovery's "Refresh My posts and services" answered).

- Final sweep (30 November): "Inspect and independently check this claim", "Inspect permitted
  Transfer experience" and "Compare or recover Organ owner identity" open the Trust Castle focused
  on that claim, that Organ or its owner identity, as the old `open_view` with a subject
  (`transfer::open_trust_for` emits the Trust tools' "trust-open" with an `Opening`); "Choose
  image…" is greyed with its form where the profile cannot be edited (inert, announced as
  unavailable; the old `disable_edit_form`); "Shared workspaces" places a Sync Castle on that Organ,
  its "Host Organ" typed and connected, as the old `workspace_sync::open_organ`
  (`workspace::OpenSharedWorkspaces`, installed by the Program; the Organ is the Sync Castle's
  setting `sync.shared-host`). Tests: `organ::answers::trust_tests`, `organ::discovery::tests`,
  `organ::pages::tests`, `workspace::tests`. Not photographed: no contact Organ or fetched
  profile in a capture.
