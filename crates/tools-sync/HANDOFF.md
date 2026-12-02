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

## Sync, Access Control and Transfer: their own old structure (1 December)

Each Castle now follows its old module (`51684cbe`), no longer the Organ Castle's frame.

- **Sync** (`directory.rs`, `blobs.rs`, `offers.rs`, `plugins.rs`; the old `sync_castle*`):
  "Personal folder" is the old switch "File sync: on / off" (15 px bordered buttons on the panel
  colour); while on, the old controls show under it — the chosen Protein (16 px, its tooltip), the
  choices of Protein, "Directory" and its box, the format (".lingua" / "Markdown (.md)") and its
  two buttons, "Save directory" — then "Reload settings" and the 14 px status (Loading…, Stopped,
  "Choose a directory and save", Running, Saving…, Saved or the error). The choices are a draft kept
  across the data's updates until saved or reloaded, as the old. The directory box is picker-only:
  it looks like the old editor and a press opens the folder picker (a grant; the Program keeps the
  saved path when none is chosen). "Folder syncs" is the old list ("name · state" at 16 px, the
  directory and "format · File origin …" at 13 px, five conflicts, Edit / Start or Stop / Remove
  with "Confirm removal" and Cancel) and editor (Name, File origin, "Absolute directory" picker box,
  the format and its buttons, "Export Protein" dropdown, Save / Cancel; a new binding starts
  stopped, as the old). Blob Sync, "Move data and pending offers" and "Plugin syncs" have the old
  lines and sizes (14 / 13 / 13 px), labels, statuses, per-copy rows ("From … · size · state",
  "Peer …", twelve entries and "Show / hide N more entries", progress, destination, error with
  "Lince will retry automatically.", "Accept and save…" / "Change save folder…" / Decline / "Cancel
  copy"), Blob Sync's "Licenses and credits" (its texts in `licenses/blob-sync`, from the old
  tree), the pending offers and local outcomes, the plugin packages, Syncs and deliveries. "Install
  / update package" is a folder picker (the old typed path is gone: picker-only).
- **Access Control** (`access.rs`; the old `access_control/ui.rs`): the 14 px captioned editors;
  "Record UID for effective authority preview" in every user form; the old standing ("Active" with
  "Soft-delete user…" and its question, optional note, "Soft-delete user" / Cancel; or
  "Soft-deleted · access disabled", when, the note and "Restore user"); the list without a mark on
  the chosen entry; a Role's "Permissions · changes save immediately …" (14 px), its 12 px note and
  the wrapping row of "On key" / "Off key"; the policy an eight-line editor; the old structured
  grants under it ("Add creation / update / deletion / restoration grant" with the old default
  properties, each "Grant N · Operation" at 16 px with its eight property toggles, the assertion
  Concept and target, "Allow adding / removing this assertion", its rules with quantity / unit and
  "Remove rule", "Remove this grant"), each a draft change the old way ("Policy draft updated. Save
  it to apply these grants."), then the advanced controls (`policy.rs`) as before.
- **Transfer** (`transfer.rs`, `transfer/detail.rs`, `transfer/form.rs`; the old
  `transfer_castle*`): its own frame (padding 14, gap 10, clipped, no outer scroll); the header,
  "+ New transfer" opening the composer at once (the old; "Creation is unavailable…" without a
  signer), "Use preset…" with the old presets only, the 12 px search caption; the old counts (All and
  Mine over every transfer, each status within Mine); "Acting Person: …" for every local viewer;
  "Connecting to the Cell…" until the data comes. The commitments board: the list (36 %) and the
  detail (64 %) each scrolling with padding 6; the list's cards are the old buttons (title 14 px,
  "status · revision N", parties, "N promises · M occurrences", "Awaiting your response" at 12 px,
  padding 12, 5 between lines, indented 12 px a tree level), thirty a page with Previous / "p / n" /
  Next. The detail is the old one (no JSON): the receipt reviews while a Person acts; "Back", the
  21 px title and the actions on its terms (Use this outcome, Propose another solution, Create a
  smaller linked Need, Edit terms, Discard unused draft, Counteroffer); audience and automation;
  journey progress; locations and "Map transfer locations"; the field preview; the facts; the
  sections on the canvas colour with "+" / "−" (Changes to my Records, Agreement with each party's
  "Checked · ready to agree" / "Agree" / "Step back" and "Find suppliers for this Need",
  Invitations, Promises with loans, activation, claims and reopening, Occurrences with claims,
  disputes, preparations, cancellations and settlements, Social delivery, Negotiation, the transfer
  tree, the evidence) and the blockers. An open form takes the board's place (the old): its 20 px
  title and Cancel, the wizard's "● N. Step" buttons, the public-history terms, a policy's effects,
  each field as a 12 px caption over its editor or a choice (with "Choose by name" / "Find matching
  names", "Add invited Person", "Choose included items"), and the footer of its kind ("+ Promise",
  "Remove promise N", the review, Back / Continue / "Sign and save transfer"; "Apply all reviewed
  changes"; the receipt review; or the summary and Confirm). The forms are built and stepped here
  with the presentation model (as the old Castle); only the submit goes to the Program. The Program's
  forms for the chosen transfer (outcomes, receipt sharing, activation with its original approvals,
  participation requests) are asked for when it is chosen and shown where the old showed them.
- Tests: `transfer::tests`, `directory::tests`, `access::tests` (headless content double).
- Not photographed this round.

## The Program-side leftovers (1 December, later)

- **Settlement and bulk-completion reviews** (the old `forms::request_preview`, `render_preview`,
  `accept_review`, `bulk`): "Review settlement" on an occurrence that may settle and has a
  `settlement_preview`; "☐ / ☑ Bulk selection" on an occurrence whose claims the Person may
  confirm, "Review selected completion claims" under the occurrences; in "Transfer tree and
  branch" each child's such occurrences ("☐ uid") and "Review selected branch claims". Such a form
  shows "Refresh review" and the Cell's review ("Request a fresh review before confirming.", the
  summary, "Use this review" or "This review is blocked or does not match the selected Person and
  quantity."); "Use this review" opens "Confirm reviewed changes" (mode "reviewed") with the old
  footer. The review is a Program run followed live (`Command::SettlementPreview`,
  `Command::BulkCompletionPreview`; `adapter/sync/transfers.rs::preview`): the engine's own
  `transfer_settlement_preview` / `transfer_bulk_completion_preview` sources, run again at each data
  change, the first row sent as data. It stops when another review is asked, a review is used or
  the form closes (`Ctx::review`, `Ctx::preview`, `Ctx::bulk`).
- **The installed signer:** the Program's transfer queries (the Castle's snapshot and the reviews)
  now run as the old local session did, with the installed signer's Person
  (`adapter/sync.rs::signed_query`, `protein::execute_for_with_signer` with
  `Engine::signer_actor_uid`); before, "create", "settle" and the other signer-bound capabilities
  never came. No backend change.
- **The allowlist** (`scoped_action`) also takes the actions of the Cell's projected forms the old
  Castle submitted: Social delivery's (`configure-transfer-delivery`, `designate-transfer-executor`,
  `set-transfer-delivery-mode`, `enqueue-` / `retry-` / `revoke-` / `refresh-transfer-delivery`,
  the hand-offs' `compensate-transfer-application`), a child's `set-transfer-child-requirement`, and
  the other projected forms of the detail (`apply-transfer-cancellation`, `set-record-stock-limit`,
  `begin-transfer-settlement` for "Prepare my Record changes"). The old Castle had no allowlist: it
  sent every form's action.
- **"Edit read selector with Protein"** and each grant's **"Edit selector with Protein"**
  (`access.rs::grants`) ask the Program (`lince_tool_hosts::ProteinSelector`, installed by
  `records.rs::open_selector`) for a Protein Castle named "Authority selector" on `{"source":
  "record","where":[selector]}`; the castle shows "Use this selector in the policy" under its form
  and results (`lince_tools_records::protein::Accept`), which puts `{"all": where}` back into the
  read selector or that grant while the policy form exists, "Selector updated. Save the policy to
  apply it." The castle opens at the view's centre (the old put it 80 × 40 from the Access Castle).
- **A plugin package's "Licenses and credits"** (`plugins.rs`): its credits, each license's name and
  text at 13 px, and "Close licenses", in the plugin editor's place.
- Tests: `transfer::tests::settlement_and_bulk_completion_wait_for_the_cells_review`,
  `access::tests::a_selector_is_edited_with_protein`,
  `plugins::tests::a_package_shows_its_licenses_and_credits`, and in tools-records
  `tests/protein.rs::a_castle_opened_on_a_selector_hands_its_record_query_back`. Not photographed.
