# Stage 011 — handoff note (agent, 2026-12-05)

Notes beside `011-see-the-cost-before-joining.lingua`, which agents do not edit. Branch
`stage-011`, cut from `stage-010` (whose host, peers, projections and chunk catch-up it builds
on). **Nothing here was compiled or run by the agent**: the code, the tests and the case wait for
CI and the manager's run. The stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Entry description | `crates/journal/src/model/share.rs` | `Ask::Preflight` (token, held revision, schema) answered by `Answer::Described(Description)`: the epoch and role a join now would get, one `Offer` per profile (the grant's whole projection, then the public one when it differs), each with its revision, published size (chunk count and bytes), the chunk manifest of what the held revision lacks (hash and size of each, `None` past 4,096), the exact bytes of the welcome a join would get now, whether it carries ops, the rows the replica decodes, and the pushes measured for that projection; and the chunk bytes the host's caps still allow (`left`). `Profile` (full, public), `Terms` on every join (request id, profile, live, limit), `Refused::Budget { needed, left }`, `Answer::Receipt { replayed }`. `SCHEMA` is 2 |
| Cost cards and the decision | `crates/journal/src/model/share/cost.rs` | `Card` keeps declared (published size, chunk sizes, host cap), verified (chunks held already), measured (pushes) and estimated (decoded memory, a live edit before any push was measured) values apart, with `Gap`s (rate of change unknown, decoded memory estimated, no push measured, no manifest). `fetching` follows the peer's fetch and the host's answer rules exactly (`MAX_FETCH`, `MAX_ANSWER`, `swap_remove`). `decide`: the first profile fitting network, memory and the host's cap is entered; first = admission, later = downgrade; continuing budget under 64 live edits = partial entry (no live updates); none = refusal |
| Host | `crates/journal/src/model/share/host.rs` | `preflight` (served to an admitted principal or a valid invitation's holder; redeems nothing; computed with the same `plan` the welcome uses). `Caps` (per principal, total) and an `Account` per principal kept across sessions: a join reserves its unpaid chunk bytes against the caps in the same step that admits it (checked before redeeming, so a refusal changes nothing); a fetch draws on its session's reservation and charges each chunk to the principal once (served again it is metered as `resent`); the rest of a reservation returns when the session syncs, edits or ends. Join request ids remembered per principal (1,024): the same join again is answered for the same session, or opens one in place of a closed one, never redeeming, reserving or counting the entry twice. A non-live session is not pushed; a public-profile session reads the public projection and edits nothing. Edits are counted once per request (the store already replays an acknowledged request id) |
| Peer | `crates/journal/src/model/share/peer.rs` | `preflight`, `enter(token, terms)`, `assess(description, token, request, budget)` (a card per offer with the chunks it holds, the decision, the join ask carrying it); `submit` keeps an edit as a draft with its base until its receipt; `retry` re-encodes the drafts on the current session (the caller sends them; never automatic); `forget` |
| Laboratory | `crates/workspace/src/scene/invite.rs`, `crates/interface/src/scene_doc/invite.rs` | In "Invite someone": "Preflight a guest editor's entry" invites a third person as an editor and shows the entry control (published size declared, entry download from the manifest with bytes reused, peak memory estimate, a live edit measured or estimated, the host's cap, what is not covered) and the guest's decision under "Budget: roomy / below the full profile / no continuing traffic / tiny"; "Join the guest within its budget" asks once more and says whether the bytes moved agree with the cost shown within one chunk; "Guest: move, lose the receipt, reconnect and retry". The lab host caps each principal at 1 MiB. Ordinary buttons and labels with the section's `look` |
| Driver case | `crates/interface/cases/workspace-011-join-cost.case`, in `BUNDLED`, tag `workspace` | The showcase end to end; output 1920 × 2600 for the longer section |

## Completion checks and what covers them

| Check | Covered by |
| --- | --- |
| B33: admission, downgrade, partial entry and refusal under caps | `share::entry_tests::b33_admission_downgrade_partial_entry_and_refusal_under_budgets` (bracket assembly with a Record bound: admission, downgrade by network and by memory, partial entry not pushed and brought forward by sync, refusal asking nothing of the host; preflight redeems nothing); `b33_the_hosts_cap_downgrades_or_refuses_and_a_join_past_it_changes_nothing` (downgrade from the host's cap; a whole-projection join past it is `Budget { needed, left }` with the epoch and account unchanged; the same invitation then enters the public profile, charged exactly its payload; a newcomer under a lower cap is refused); `b33_simultaneous_joins_cannot_spend_the_same_capacity` (both see room, the first reserves as admitted, the second is refused and changes nothing); `a_preflight_discloses_nothing_unauthorized_and_entry_rechecks_what_changed` (no description for a stranger or someone else's token; a visitor's lists the public projection only; visitors turned off or the document grown between estimate and entry are refused at entry without redeeming); `cost::tests`; the laboratory test and the case |
| Reconnect after a lost reply without charging or applying the same request twice | `a_lost_welcome_answer_or_receipt_is_neither_charged_nor_applied_twice`: a lost welcome with the session kept (same session, one entry, same reservation, invitation redeemed once); a lost chunk answer (charged once, metered as resent); a lost welcome with the connection closed (a new session for the same request, the one-use invitation not redeemed again: a new request with it is `Used`); a lost receipt (after reconnecting the draft is retried and answered `replayed` with the first seq; log position, account edits and the visitor's pushes each moved once) |
| The cost shown before joining agrees with the bytes then transferred, to within one chunk | `the_cost_shown_before_joining_agrees_with_the_bytes_then_transferred` on `doc::grid(10_000, 100)` (B45's size): a visitor and an editor joining with nothing, the visitor coming back after ten edits to chunks by hash (window of four), the editor coming back to operations (asserted exact); bytes counted as every frame both ways plus its 4-byte length. Also the laboratory's "agree within one chunk" status |

The card's entry download is exact by construction when nothing changes between preflight and
join: the welcome's size is the host encoding it, the fetches follow both sides' rules. "Within
one chunk" is the largest chunk the entry downloads.

## Design items

- **D05.8 Hosting** — the H3 cost card is computed from chunk sizes, before joining, from the same
  projection and manifest the catch-up sends.
- **R0248–R0258 (H3)** in part: bounded description pinned to log position, epoch and revision;
  declared / verified / measured / estimated values apart; continuing traffic per edit, never a
  finite size; reservation before work through one admission decision; reconnect neither resets a
  cap nor re-admits for free; downgrade, partial and refusal states. **R0260**: a changed
  invitation or a larger manifest between estimate and entry is rechecked at entry (`Terms::limit`,
  refusal before redeeming).

## CI fix (first run)

On 99ea160fe the network-budget downgrade never fired (`entry_tests` and the laboratory test).
The cause: `Terms::limit` was a variable-length integer and a card's join ask carries the budget
as its limit, so a few-KiB budget made the ask 2 bytes shorter than the roomy one the "below the
full profile" budget was derived from, and the whole profile fit again. The limit is now 8 fixed
bytes, and the test asserts that a card does not depend on the budget it is judged against.

## Not done, and places unsure to compile

- Accounts, reservations and remembered join ids live in the host's memory: a host restart forgets
  them (B35's restart with uncertain replies is not covered). Peer drafts are in memory too.
- Peak disk (R0253) is not on the card; memory is retained chunks + payload + decoded estimate
  (320 B a placement, 1 KiB a definition) + largest answer. No benchmark (R0258).
- Re-sent chunks are free; a principal that keeps losing answers is metered (`resent`) but not
  capped.
- The laboratory's "below the full profile" budget is the whole entry minus one byte: it shows a
  downgrade only while the public projection is smaller (a Record bound), else a refusal.
- Unsure: borrow splits in `Host::fetch` (`paid` from `self.ledgers` beside `self.left`) and
  `Host::join` (`interest` moved in the returning retry branch, used later); `Peer::assess`'s
  `terms` closure; `count(40)` as the minimum encoded offer; whether the case's 1920 × 2600
  output keeps every label on the output; the `entry_tests` sharing `tests`' helpers by
  `pub(super)`.
