# Trust Castle: parity list

From the old module (`crates/interface/src/native/trust_castle*`, 10 files and `snapshot.rs`). Each line is **built**, **changed** (built, with the difference) or **dropped**, with its reason. Texts the user reads are the old ones unless a line says otherwise. Nothing here has been run: code and `cargo check` only, by the owner's order of 28 November.

## The panel (`trust_castle.rs`, `ui.rs`)

- T1 **built** — A panel titled "Trust Castle" that scrolls, with the note that signed contacts do not prove reliability, independent people or physical delivery.
- T2 **built** — A status line (the notice), announced politely when it changes; it starts with "Choose the Person whose evidence you want to manage."
- T3 **changed** — "Waiting for the Cell…" while a question is under way, now with a **Stop** button: every question is a run (`World::run`), the state flips at once and the wait ends at the Cell's next check. Long work (an analysis, a path search, a claim check, a remote review or verification, a recipe recomputed) says "Working on the Cell… this may take a while".
- T4 **built** — One question at a time: another is refused with "Wait for the current request".
- T5 **built** — The identity choices are asked for once when the panel is first built, and again with "Refresh identity choices".
- T6 **built** — The acting Person: a field and up to 16 "Use {Person}" buttons while the Cell names none; "Acting Person: …" when it does. Typing or choosing another Person clears every draft and result.
- T7 **built** — An Organ administrator chooses the reader: Person grants or Organ grants.
- T8 **built** — "My retained disclosures" and "Clear private results" (everything but the acting Person back to a new castle's).
- T9 **changed** — The old panel was one long form built again whole after every press. Now it has nine sections as tabs (Contacts, Paths, Analysis, Ask around, Organ roots, Sharing, Custody, Claims, Recipes); only the chosen one has rows, a press changes only what it concerns, and what is typed keeps its caret. The Cell's newest result shows below whichever section is open.
- T10 **built** — A change of the draft (typing, a choice, a condition) drops the reviews waiting for a signature, and an answer that comes for the older draft is dropped with "Draft changed. Refresh retained disclosures to see completed requests."
- T11 **built** — A refusal shows as the notice, in the Cell's words without its category prefix; a form that does not read is refused by the adapter in the old texts ("Choose 1–366 days", …).
- T12 **dropped** — "The viewer changed. Private drafts and results were cleared." on a new session or a lost connection: the new program has no session change yet (one viewer per run). A different Person named by the identity choices still clears everything (T6).
- T13 **built** — "Open … Record" buttons open the Record's full view: the castle emits "trust-open-record" with the uid, the Program turns it into the Record components' "open-record".
- T14 **built** — Copy buttons use the clipboard (`World::copy_text`) and say what was copied.
- T15 **changed** — Opened by other components through one named event, "trust-open" (`Opening`): a Person's or Organ's permitted Transfer experience (analysed at once), a profile's signed claim, an Organ's owner identity, sharing one piece of evidence. The old "focused" views that hid the rest of the form are the matching tab. The buttons that emit it live in the components that showed them (the Record view, the profile, Organ identity, receipts): see HANDOFF.
- T16 **changed** — Nothing of a castle is saved with the workspace except an opening it has not taken up yet (drafts and results are private, as before).

## Contacts (`ui.rs`)

- T20 **built** — Disclose a contact: issuer (Person or this Organ, for an administrator), contact kind, contact Record with up to 12 "Choose {profile}" buttons, audience public or selected with other viewers, term in days, issuer revision, statement or withdrawal.
- T21 **built** — "Preview exact disclosure", the review (issuer, contact, revision, expiry, audience, signing key) and "Sign and retain reviewed disclosure".
- T22 **changed** — Import signed evidence: the field and "Verify and retain imported disclosure". The note about keys and "Compare candidate Person signing key" are always shown; the old panel parsed the field on every build to choose between them, and the adapter now answers "Use normal Organ identity controls to recognize an Organ root" for an Organ's disclosure.
- T23 **built** — A compared Person key: the key, the fingerprint, and "Accept independently compared Person key" for an administrator, checked against the exact imported key.
- T24 **built** — The list of retained disclosures: inspect, prepare export, and for one's own current revision "Revise disclosure" and "Review withdrawal" (they fill the form); "Older disclosures".
- T25 **built** — A disclosure inspected: its Record, authority at last check, the document as text, "Review minimal evidence sharing", "Copy reviewed portable disclosure".

## Paths (`ui.rs`)

- T30 **built** — Anchor kind and Record, depth, mutual or unilateral, exclusions everywhere.
- T31 **built** — Conditions of five scopes (target, intermediary, issuer, counterparty, endpoint), including or excluding, at most 64 per scope: typed identities, known or unknown contacts, an Organ proximity range with each end included or not; "Remove condition".
- T32 **built** — "Find permitted observed paths": each path with its names, distance and whether it includes unilateral evidence, the partial-results note, and "Inspect signed hop proof".

## Analysis (`analysis.rs`)

- T40 **built** — The subject, role, counterparty basis, path requirement, all-visible counting, identity budget, three evidence classes, four weights, two caps, the period, the saved name.
- T41 **built** — "Select exact activity and unit versions" resolves the Concepts typed; the definitions selected are listed, with "Use all permitted activity definitions".
- T42 **built** — "Analyze local evidence": checked time, coverage and policy, groups, reports, protocol context and withheld histories, 64 of each per page, with their Record buttons and "Analyze only this exact activity definition".
- T43 **changed** — Recorded binary64 numbers are written by the adapter beside the bits (`decimal`); the text is the same.
- T44 **built** — Save, list and load private queries; a loaded query fills the form. **Changed:** loading replaces the query's and paths' conditions and leaves those of sharing and custody (the old code cleared them all).
- T45 **built** — Additional path-only exclusions of a loaded query are shown and can be cleared.

## Ask around (`remote_controls.rs`)

- T50 **built** — Include disclosed contacts or not; "Review questions and replace prior transient query" forgets the job before it.
- T51 **built** — The local analysis that came with the review; the questions and recipients as they would be sent, in pages; "Start exactly reviewed questions", refused when the questions, reader or policy changed.
- T52 **changed** — The old panel polled the job once a second with its own requests and a "Refresh query progress" button. Now Start is one run that follows the job (the adapter asks once a second, each state its partial result) until the job rests; there is no refresh button. While it runs, "Cancel query and discard evidence" stops the run and the Cell forgets the job; afterwards Cancel and "Forget transient query" ask the Cell.
- T53 **built** — Progress: state, bytes, events, time, each endpoint, the originals collected (16 per page) with "Open original and recheck signature".
- T54 **built** — "Verify and analyze permitted local and collected originals" once the job completed or expired: the merged analysis, the claim checks with "Review changed claim scope in a separate check", the merged proof in pages with eight signatures per page, and "Review additional public proof-source and contact questions".
- T55 **built** — One collected original in pages, "Copy minimal original artifact" and "Explicitly retain an owned evidence copy" (a contact, a claim or a receipt).
- T56 **built** — Changing the draft or closing the castle forgets the job (the run is stopped, or the Cell is told).

## Organ roots (`root_controls.rs`)

- T60 **built** — The Organ's Record and the key-control proof; inspect the retained history, preview the recognition, and for an administrator accept it, checked against the reviewing Person, the Organ and the proof.
- T61 **changed** — "Issue public key-control proof on this owner device" is offered to any administrator (the old panel offered it only while the Organ typed was this Organ, compared on each build); the Cell refuses another Organ.
- T62 **built** — The proof issued with "Copy public key-control proof"; the root history; the audit Record.

## Sharing (`serving_controls.rs`)

- T70 **built** — The source Record, the evidence type (receipt, contact, claim), a fixed document or a recipe's changing outputs (claims only), the term, the reader conditions.
- T71 **built** — "Preview exact evidence sharing": the document hash and end, the exact document in pages, "Copy original minimal document", "Enable exactly reviewed evidence sharing" (refused when the source, audience or Person changed).
- T72 **built** — "List my serving approvals": each with inspect, its Record, and "Stop this serving approval" (the approval Record is deleted); "Older serving approvals".

## Custody (`custody_controls.rs`)

- T80 **built** — "Load current custody settings" fills the form (and its three scopes of conditions); for an administrator: custody and forwarding on or off, quota, items, retention, conditions, "Apply the displayed custody policy" (the version loaded is required), "Clean expired custody payloads".
- T81 **built** — The retained evidence and the forwarding jobs, in pages; a retained original in pages with "Copy canonical signed original".
- T82 **changed** — "Cancel this reviewed delivery" needs the offer's hash: the adapter names it on each delivery (`offer_hash`).

## Claims (`claims.rs`, `profile_claims.rs`)

- T90 **built** — Category, title, amount, comparator, metric, as-of, claim identifier, revision, statement or withdrawal (which sets the amount to 0).
- T91 **built** — "Preview exact manual claim", the review and "Sign and retain the reviewed claim"; import a signed claim; list the retained claims about the selected profile.
- T92 **built** — A claim inspected or checked: provenance, the exact activity definition, the statement, "Check locally using my source policy", export, its Record, revision and withdrawal for one's own, copy; a check's support line and its analysis; a credential check.
- T93 **changed** — Enumerations in a claim's lines are written as the Cell writes them ("at_least", "quantity") where the old panel printed Rust's names ("AtLeast", "Quantity").
- T94 **built** — A profile claim snapshot: its lines, the withdrawn and expired notes, "Inspect snapshot signing authority without importing", "Check snapshot locally using my source policy".
- T95 **changed** — The check kept of a snapshot (at most eight): the old panel matched it by the hashes of the document and of the checking query; the component matches the document and the whole form, so it shows again only while nothing in the form differs from when the check was made.

## Recipes (`recipe_controls.rs`)

- T100 **built** — Recipe identity, revision, permit days, refresh seconds, paused or enabled after approval; "Review exact automatic-publication scope", the review's five lines and "Sign and save this exact publication permit".
- T101 **built** — The private recipes listed; one inspected: status, recompute, pause, enable, revoke, share its changing outputs, inspect the last output, revise (fills the form), its Record.

## Not ported

- T110 **dropped** — The old module's own Laboratory fixtures (`tests.rs`): tests are written with the new code (port rule 5).
- T111 **dropped** — The backend's performance counters around the panel (`nucleus::performance`): a component crate does not depend on the backend.
- T112 **none** — Sound cues: the old module plays none, so there is no call site to leave for the media core.
