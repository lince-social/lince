# Stage 088 — handoff note (agent, 2026-12-05)

Notes beside `088-visit-the-same-place-from-two-different-devices.lingua`, which agents do not
edit. Branch `stage-088`, cut from `main` (providers 087 and 016 are there) with `origin/stage-036`
merged, since provider 036 was not on main yet (conflicts in `crates/scene/src/doc.rs`,
`crates/workspace/src/edit.rs`, `crates/component-hosts/src/lib.rs`, `driver/suite.rs` and
`crates/journal/src/model/tests.rs` resolved by keeping both sides; 036's store test appended to
main's tests). **Nothing here was compiled or run by the agent**: the code, the tests and the case
wait for CI and the owner's run. The stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Hosted place | `crates/interface/src/hosted_visit.rs` | The street (sixteen segments), the house and the ball from a public closure, and four house-interior rooms from the editor's restricted source, as a model document on the one store; stage 016's `Server` with one grant per principal (host: everything; editor: both sources, all fields but Records; visitor: the public closure, poses and names) |
| Devices | same | `Device`: principal, detail (page size), runtime cap in bytes, presence handle. `estimate` is the exact bytes of every item its grant delivers for its first view, before joining (D05.8). `walk_to` subscribes to the cells of its view (D04.7), fetches only items whose revision hash it lacks, keeps only its view, admits nothing beyond its cap, records peaks; a refused request clears what it holds |
| Edits | same | `Session::move_ball`: only the host and the editor edit (a visitor's input is refused); the accepted move goes to `Server::note`, which names the principals whose subscription heard it; they refetch the changed item alone |
| Presence | same | 20-byte samples (D03.6): handle, frame, millimetre position; sent on change, a heartbeat each second, expired after three missed heartbeats |
| Laboratory | a button in `driver/panel.rs` | "Two devices": the replay's status line and lines (entry estimates, published fields, the house as each sees it, the edit, the refused input, the revocation, the reconnect, each device's held, peak and fetched bytes and presence bytes, the host's receipts) |
| Driver case | `crates/interface/cases/workspace-088-two-devices.case`, in `BUNDLED`, tag `workspace` | The replay |

## Completion check and what covers it

| Check | Covered by | Notes |
| --- | --- | --- |
| Walk the route on both clients, edit as the authorized participant, revoke a grant and reconnect; check published fields, input ownership and each device's peak costs | `hosted_visit::tests::the_entry_estimate_is_what_joining_fetches`, `the_visitor_sees_the_public_place_with_poses_and_names_only`, `only_the_editor_edits_and_the_heard_change_is_fetched_alone`, `a_revoked_device_holds_nothing_and_a_reconnect_fetches_only_the_change`, `a_small_cap_admits_nothing_beyond_it`, `presence_is_small_sent_on_change_and_expires_after_three_heartbeats`, `the_replay_stays_within_its_declaration`; the case | Peak costs are the bytes and items held and fetched, counted from the encoded replies; GPU and RAM are not measured |

## Remaining limits

Both devices live in one process and talk to the server by calls, not over transport; the views
are lists in the Laboratory, not two rendered windows; no external sign-in, slow reader or host
restart; 036's supplied character is merged but not used as the participants' presence avatar.
No codec change.

## Unverified

Everything compiles only in CI. Places I am least sure of: `walk_to`'s `subscribe(..).and_then(|()|
fetch(server, ..))` borrow of `server`; the retained-key vector borrowing `items` before they are
moved; the stage-036 merge (its interface page and window registration were taken as they were,
against a newer main).
