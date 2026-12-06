# Stage 010 — handoff note (agent, 2026-12-05)

Notes beside `010-invite-someone-to-a-tiny-document.lingua`, which agents do not edit. Branch
`stage-010`, cut from `stage-006` with `main` merged. **Nothing here was compiled or run by the
agent**: the code, the tests and the case wait for CI and the manager's run. The stage is not
passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Hosting a tiny document | `crates/journal/src/model/share.rs` | `Principal` (identified actor, or a visitor's connection identity), `Role` (visitor, viewer, editor, manager), `Kinds` (one bit per kind of `Field`), `Grant` (read and write masks and an editor's ceiling of placements, compiled per principal, schema and policy epoch), `project` / `project_op` (the projection a read mask sees: a visitor's has no Record binding, behavior selection or canvas link), `Interest` (cell-id ranges) and `cell_of` (a pose's 1 m cell on a Z-order curve), `Policy` (viewers, editors and managers by actor, the editors' ceiling, visitors off unless turned on, admitted visitors, an epoch that moves on every change), `Token`, `Refused`, and the wire: `Ask` (join, sync, fetch, edit, leave), `Answer` (welcome, update, chunks, receipt, left, refused), `Update` (log position, projection revision, the missed projected ops when the host still has them, the hashes of the missing chunks), all with the journal's explicit codec |
| The host | `crates/journal/src/model/share/host.rs` | `Host` owns the `ModelStore`. `invite` (a visitor's invitation names no one and needs visitors on; any other names its person; lifetime and uses; only the token's BLAKE3 digest is kept), `revoke` (roles removed, their invitations cancelled, sessions closed), `set_visitors`, `set_ceiling`, `accept_local` (the host's own operator: the only trusted-local path), `serve` (one ask from the principal the transport authenticated), `pushes`, `close`, `participants`, `projection`, `whole`. One projection per read mask, each a `Tree` whose chunks go into one content-addressed map; every accepted edit is folded into each projection (a rewritten leaf and its branches) and kept in a window of recent ops (256). Every request is served against the grant the policy gives its principal now; a chunk is served only to a session it was offered to; an edit is accepted through field-level acceptance with the session's actor, never `None` |
| A peer | `crates/journal/src/model/share/peer.rs` | `Peer`: a replica of its projection. An update's ops are applied, the chunks they produce made locally and the revision checked; otherwise only the chunks it lacks are fetched by hash, each checked against its BLAKE3 hash on arrival (damaged or unasked chunks refused), and the revision read back with `tree::load` (every digest and the shape checked again). A replica that does not read back asks once more naming nothing and fetches only what it still lacks |
| Difference by hash | `crates/journal/src/model/tree.rs` | `missing(get, from, to)`: the chunks of `to` a holder of `from` lacks, walking both trees together and only where digests differ (M1.R5's "compare and sync in time proportional to their difference") |
| The existing host policy | `crates/engine/src/workspace_sync.rs`, `workspace_sync/document.rs` | `Policy::visitors` (serde default false, written only when on) and `Layout::document` (the tiny document's id, validated as a short plain id; never its graph). `Engine::workspace_document_access(principal, workspace)` decides `DocumentRole` with the workspace's own checks: an identified person through `workspace_required_on` and `workspace_permission_on` (access control → manager, update → editor, else viewer), always as that actor; a visitor only when `visitors` is on. `epoch` is the workspace revision |
| Laboratory | `crates/workspace/src/scene/invite.rs`, `scene.rs`; `crates/interface/src/scene_doc/invite.rs`, `scene_doc.rs` | "Invite someone" in the Scene document inspector, Showoff only, collapsed by default, same `look` controls as its neighbours. Host the bracket assembly (store `showoff-invite` in the Program's data directory; editors reach Bracket assembly 1 only), invite an editor, allow or stop restricted visitors, invite a visitor, the editor's move / move of the other bracket (refused) / Record binding / ten moves, the visitor's move (refused), disconnect and reconnect the visitor (the status says how many operations and chunks and bytes coming back moved, beside the whole projection's bytes), revoke both, deliver their delayed requests. The host and both peers are loopback peers in the Program, joined by the bytes of each ask and answer |
| Driver case | `crates/interface/cases/workspace-010-invite.case`, in `BUNDLED`, tag `workspace` | The showcase end to end in one process |

## Completion checks and what covers them

| Check | Covered by |
| --- | --- |
| The editor changes the allowed object, the visitor inspects its public projection; after revocation a delayed request neither exposes nor changes private data | `lince_journal::model::share::tests::an_editor_changes_the_allowed_object_and_revoked_requests_expose_and_change_nothing`: the editor (invited by name) binds a Record to Bracket assembly 1 and moves it; the visitor (admitted only after visitors are on) holds exactly `project(doc, PUBLIC)`, its revision is the visitor projection's, and no chunk it holds contains the Record's 16 bytes; the editor's move of Bracket assembly 2 is `NotAllowed(Pose)`, the visitor's edit `ReadOnly`, its fetch of a private chunk `NotAnnounced`; an edit and a fetch made before the revocation are delivered after it and refused, the store's log position and revision unchanged; coming back is `NotAdmitted`, the cancelled token `Unknown`, the used pass `Used`; every receipt carries the editor's actor. `scene_doc::invite::tests::the_editor_and_the_visitor_join_come_back_and_are_revoked` and the case |
| Reconnect the visitor after ten edits: only the missing operations and chunks are sent; bytes follow the difference | `a_visitor_coming_back_after_ten_edits_is_sent_only_the_difference` on fixture B45's 10,000 placements: with the ops kept, coming back receives the ten ops, fetches no chunk, moves under 6 KiB and under a fiftieth of joining; with the window at four, it fetches at most two chunks per edit beside the two roots, moves under a tenth of joining, and one edit moves less than ten. Bytes counted as every frame plus a 4-byte length |
| 02.T06: identified and restricted-public principals, current viewer/editor/manager/ceiling checks, no guest route to trusted-local authority, no failed or expired invitation widening access | `failed_or_expired_invitations_never_widen_access` (someone else's token, a visitor holding an editor's token, a forged token, an expired one, a visitor's invitation after visitors were turned off: the policy's epoch and roles unchanged); `a_grant_compiles_once_per_principal_schema_and_epoch` (and a viewer is read-only); `crates/engine/tests/workspace_document.rs` (the workspace policy: the editor through the editors' audience, a stranger, an empty and an unknown actor refused, visitors only when on, a policy change making the editor a viewer at a new epoch and turning visitors away) |
| D04.7 interest | `a_session_hears_at_once_only_of_edits_in_its_interest`: a move outside the session's cell is not pushed; the next move inside it is, and carries the skipped move too |
| Verified chunks | `a_damaged_or_unasked_chunk_is_refused` |

## Design items

- **D05.8 Hosting** — the host sends operations and chunk hashes; a peer fetches missing chunks by
  hash, checked on arrival. The cost card of H3 is stage 011's (`Host::whole` gives the bytes of a
  projection's chunks it can start from).
- **D04.7 Sparse subscriptions** — a grant compiles to one read and one write mask per principal,
  schema and epoch, cached and recompiled when the epoch moves; interest is a set of cell-id
  ranges deciding which sessions are pushed an edit at once. *Scoped for this stage:* the replica
  is the whole authorized projection of a tiny document; an interest-shaped replica (only the
  chunks of cells of interest) is stage 016's and 088's.
- **SH.R1** in code as above; **SH.R2** only its reliable-stream part: asks, answers and pushes are
  one ordered stream of frames; no datagrams, presence or heartbeat (stage 015). **SH.R3** in code.
- **02.T06** — the workspace policy decides roles (`workspace_document_access`) and refers to the
  document; the tiny-document host carries invite / redeem / revoke, visitors off by default,
  original-author revalidation (an edit is recorded with the session's actor, its writes and reads
  checked against the grant now). Public publication without an invitation is not offered.

## Not done, and places unsure to compile

- **No network transport.** The host and peers exchange the bytes of asks and answers in one
  process. Running them over iroh (a `lince/tiny-document/1` ALPN beside `ALPN_LIVE`, the session
  bound to the node id the handshake authenticated, chunks over the engine's `iroh-blobs` path for
  bao-verified ranges of larger blobs) is not built; a tiny document's chunk is the unit of a
  verified range here. The engine's `workspace_document_access` is not yet what feeds
  `share::Policy`: the laboratory's host keeps its own policy of the same shape.
- The case shows the host and both peers in the Program; a second process is the tests' business.
- Invitation tokens are 32 bytes from BLAKE3 over the standard library's random hashing keys, a
  fresh id and the time (the journal has no OS random source); good for the laboratory, to be
  replaced by the engine's `getrandom` when the transport lands.
- The peer keeps every chunk it ever received (no collection); host projections keep every chunk
  and up to 4,096 revisions each in memory.
- Revoke-then-regrant, lost replies over the stream and host restart (02.T07, B35) are stage 011's.
- Unsure: the field borrows in `Host::advance` (`store`, `chunks` and `views` borrowed apart) and
  in `Peer::update` (`self.doc.as_mut()`, `self.tree.as_mut()` beside `&self.chunks`); the let
  chains in `scene_doc/invite.rs` (`Revoke`); `std::hash::RandomState` and `hash_one` in `mint`;
  `Showcase::invite` deriving its folder from `behavior`'s so that the five `Showcase` literals in
  `scene_doc.rs` stay untouched; whether the opened section fits the 1920 × 2000 output.
