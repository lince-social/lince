# Stage 012 — handoff note (agent, 2026-12-05)

Notes beside `012-delegate-a-bounded-edit-to-fiote.lingua`, which agents do not edit. Branch
`stage-012`, cut from `stage-006` with `main` merged. **Nothing here was compiled or run by the
agent**: the code, the tests and the case wait for CI and the manager's run. The stage is not
passed. No test or showcase contacts a model provider: Fiote's provider is a scripted Actor.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Delegation | `crates/journal/src/model/delegation.rs` | `Delegation`: id, named delegator, the Actor's name and the actor id its edits carry, source revision and log position, scope (placements, and every placement posed in their frames through frame parents; copies the Actor creates join it), budget of edits and edits used, revoked. At most 64 edits, 256 scope placements, 16 delegations a document |
| One command path | same | `Desk::inspect` gives an `Offer` (revision and position read at, readable `Target`s with slot, object, definition name, parent and metres, the `Available` operations, the receipts the client may read) from one function for both clients: the native controls (`None`) see every placement and every receipt, the Actor its scope and its own receipts. `Operation`: `PlaceCopy { source, at }`, `Move { target, to }`, `Undo { request }`. `Desk::native` and `Desk::answer` both go through one private `command`: scope check (Actor only), availability against a fresh offer, planning into `DocOp`s, one `Edit` (actor `None` or the delegation's actor id) through `ModelStore::accept_guarded` with `Guard::of(edit, seen)`, `seen` being where the client read |
| Requests | same | `Desk::ask` captures an `Ask` (request id, delegation, delegator, Actor, actor id, source revision, offer); a newer ask of the same delegation supersedes the waiting one. `Desk::cancel`, `Desk::revoke`. `Desk::answer` applies the Actor's operation only while the request is current, the delegation stands and has edits left, the target is still in scope and nothing the operation read changed since the ask; else `Refused::{Superseded, Cancelled, Revoked, Spent, OutOfScope, Unavailable, Expired, Store(Conflict)}` and the document is unchanged. A retry of an answered request returns its `Done`. `Desk::delegate_with(store, id, provider: Option<&mut dyn Actor>)`: no provider → `Refused::NoProvider` and nothing waits; a failing provider → its ask is cancelled |
| Undo (D02.8) | same | `Operation::Undo` is the guarded inverse of a recorded edit (`doc::inverses`), read at that edit's log position, applied as a new edit; native and delegated edits share one history, so the operator undoes what Fiote did. `Done` records receipt, delegation, created and changed slots, ops, `undone_by`, `undoes`, and the native commit time in microseconds (metered apart from the provider's time, `Delegated::provider`) |
| Persistence | same | `Desk::save` / `Desk::open`: delegations and the last 64 done edits in one file (magic `LINCEDLG`, format 1, CRC-32C, temporary file, sync, rename); waiting requests are not saved, so a late answer after a restart is `Expired`. The receipts are the store's own |
| Provider | same | `trait Actor { fn answer(&mut self, ask: &Ask) -> Result<Operation, Text> }`; `Scripted<F>` for tests and the laboratory |
| Laboratory | `crates/workspace/src/scene/delegation.rs`, `scene.rs`; `crates/interface/src/scene_doc/delegation.rs`, `scene_doc.rs` | "Delegated edit" in the Scene document inspector, Showoff only, collapsed by default, after "Selectable behavior", same `look` controls. "Open the delegation example" (store `showoff-delegation` in the Program's data directory: the bracket assembly, Bracket assembly 1 delegated by "Local operator" to "Fiote", 3 edits). Lines: store, delegation (scope, edits used, revoked, source revision), provider, each placement's X and whether it is in scope, "Fiote sees: …" and "Native controls see: …", waiting requests, the meter, receipts ("Entry N · Fiote for Local operator · created Bracket assembly 3"). Buttons: ask Fiote to place a copy / move its copy / move Bracket assembly 2, deliver Fiote's answer (oldest request first), cancel, revoke, disconnect / connect the provider, move each placement by hand, undo the last edit by hand, save and reopen |
| Driver case | `crates/interface/cases/workspace-012-delegated-edit.case`, in `BUNDLED`, tag `workspace` | The showcase end to end |

## Completion check and 02.P03 / 02.W03 cases

| Check | Covered by |
| --- | --- |
| Authorize one edit, inspect both identities, undo it manually, cancel a second request; a revoked or delayed result cannot change the document | `lince_journal::model::delegation::tests::fiote_creates_and_moves_an_allowed_occurrence_and_the_operator_continues_natively`; `revoked_superseded_cancelled_and_absent_change_nothing_and_native_editing_continues`; `a_delayed_answer_lands_only_when_what_it_read_is_unchanged`; `scene_doc::delegation::tests::fiote_edits_under_the_delegation_and_the_operator_continues_by_hand`; the case |
| Fiote inspects / creates / moves an allowed occurrence; returned ids and receipts; native undo / edit / save continue | the first core test (create, move its copy read from its own receipt, native undo of Fiote's move, native edit of the copy, snapshot, reopen: receipts, identities, edits used and undo kept) |
| Captured out-of-scope target | `a_target_outside_the_scope_is_refused`: a target the Actor names outside the scope; a target captured in scope through its frame parent, then reparented out before the answer (the scope is checked again on acceptance) |
| Revoked delegation, superseded request, absent provider | the third core test (also a cancelled request and a failing provider); the Program test and the case |
| Compare effects through the same validation boundary | `the_same_move_has_the_same_effect_native_or_delegated`: the same move from the same document, native and delegated, plans the same ops and gives the same document and revision; only the actor differs |
| Native operation usable while the provider waits or fails | native moves between an ask and its answer in the core and Program tests and in the case; with the provider absent the native move lands |
| Native input/commit latency apart from provider latency | `Done::commit_us` and `Delegated::provider`, shown on the meter line. Nothing timed against a budget; no token or network cost exists with a scripted Actor |

## Design items

- **D02.7 One command path** — on the one store, the native controls and a delegated Actor share one
  offer, one availability check and one command into `ModelStore::accept_guarded`; every edit is a
  typed `Edit` with its actor and publishes its change set. *Not done:* the first store's
  inspector and the canvas broker's existing Fiote scene requests (`nucleus::canvas::scene::operation`,
  `scene_doc::canvas`, `accepted::submit`) still go through `engine::canvas::scene_edits` on the
  first store; drawing, physics and sharing still do not subscribe.
- **D02.8 Undo and overlays** — undo of native and delegated edits is a guarded inverse applied
  as a new edit, in one history; a later write refuses it as a conflict. Overlays unchanged.
- **02.T09** — Actor (actor id and name), delegator, captured scope with parents, expected base
  (the ask's read position) and request identity carried through ask, answer and receipt;
  revalidated at acceptance; no model answer or name grants access.
- **02.T10** — partly: permission-aware discovery, typed inputs, readable target identities and
  receipts with created / changed ids, diagnostics as `Refused`, cancellation. *Not done:* the
  delegation is not reachable from Fiote's real tool/provider integration (`crates/fiote`,
  `engine::canvas`), so no configured provider is demonstrated on B01; "pending progress" is only
  the waiting-request list.

## Not done, and places unsure to compile

- One delegation file beside one store; delegations are per document, not tied to the engine's
  Actor/Agent Records or Organ policy (the delegator and the Actor are names, the actor a fresh
  `Pid`). A crash between an accepted edit and the desk's save loses that `Done` (its receipt
  stays in the store).
- Scope is placements and their frame children; a definition-level scope is not offered.
- Unsure: `Some(&mut fiote as &mut dyn Actor)` with the closure return types annotated in the
  tests; `.map(|slot| s.name(*slot).into()).collect()` into `Vec<Arc<str>>` in the Program's
  `view`; `use super::*` in `delegation/tests.rs` reaching the parent's private imports;
  `#[derive(Default)]` on `view::Store` (needs `Arc<str>: Default`). The case has not been run:
  whether the opened section's many lines fit the 1920 × 2000 output, and the meter's wording.
- Expect trivial merges with 007 and 010 in `scene_doc.rs` (one field and one line in each of the
  New, Open and example arms) and `crates/workspace/src/scene.rs`.
