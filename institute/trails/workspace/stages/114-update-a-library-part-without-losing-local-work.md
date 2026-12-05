# Stage 114 · Update a library part without losing local work (handoff note, agent, 2026-12-05)

Notes beside `114-update-a-library-part-without-losing-local-work.lingua`, which agents do not
edit. Branch `stage-114`, built on `stage-113` (the parts catalogue) merged with `main`. The stage
is **not passed**: the code was written without compiling or running it (the swarm's rule; the
`stage-114` push runs `.github/workflows/stage-checks.yml`), so nothing below is observed or
measured yet.

## What was built

| Item | Where | What |
| --- | --- | --- |
| ELB.T04 — pin the imported revision | `crates/ecad/src/catalogue/refresh.rs` (`Fork::new`, `Fork::pin`, `Pinned`) | A `Fork` holds 113's locally permitted closure (`Package`) as the pinned revision: source identity (catalogue/library/key), source revision, catalogue file hash and every packed file with its hash (checked on `new`, `review` and `reopen`; `Package::verify` in `closure.rs`) |
| ELB.T04 — local fork | `Definition`, `Key`, `PinField`, `LocalEdit`, `Fork::edit`, `Fork::local_changes` | A definition is a flat map of comparable fields: symbol and footprint names and file hashes, license, every catalogue field, and per symbol pin its pad, role, requirement and model pin. The local layer starts equal to the pinned one; `Fork::edit` changes one field (model pin, pad, role or a catalogue field), imports the part again over the pinned files and writes it into the `Document` as one revision, so every instance of the part sees it. The part's version reads `1 + local` while the layer differs |
| D09.3 — three-way refresh as an overlay | `Fork::review`, `Review`, `Change`, `Outcome`, `Choice` | The pinned revision, the upstream update (the same part fetched again) and the local layer are compared over one held document revision and fork version. Only differing fields are listed, each with its three values and its outcome: taken from upstream, kept local, changed alike, or conflict. `Review::choose` settles a conflict or overrides an outcome (source files are not forked locally: choosing local for them is refused). `Review::preview` builds the merged part unpublished; dropping the review discards it |
| ELB.T04 — stable correspondence | `correspond`, `same_names`, `Review::{renamed, added, removed, notices}` | A terminal is identified by its symbol pin number; its name is shown, never matched. A renamed pin keeps its terminal id (`pin 1 renamed K → CATHODE upstream: still terminal 1, matched by its number, not its name`); an added pin takes a fresh id (never a removed terminal's); a removed pin leaves the part, a local edit on it is reported as dropped, and a removed terminal still on a net or a module port blocks the accept; a removed and an added pin sharing a name are reported, not remapped |
| ELB.T04 — accept only resolved changes; undo | `Review::problems`, `Fork::accept`, `Accepted`, `Fork::undo` | The accept is refused while a conflict is unsettled, a model pin is mapped twice, a model pin is not a terminal of the upstream model, a removed terminal is connected, the merged part does not import, or the document or the fork changed since the review. It writes the merged part as one `Document::edit` revision and pins the fork to the upstream revision with the merged fields as its local layer. Undo applies the guarded inverse (only while the part and fork are as the accept left them) as a new revision and restores the fork |
| DEB.7 — part knowledge keeps its provenance | the pinned `Package` and catalogue fields | Catalogue fields (revision, forward voltage, datasheet, rights) are compared like mappings, so an upstream change of a parameter shows as taken from upstream with its pinned value beside it; the parameters' provenance stays in the pinned and upstream packages |
| Persistence | `Fork::save`, `Fork::reopen` | JSON payload (34 MiB limit) for the persistence owner; reopening checks the closure's hashes, that the pinned definition matches the closure, the terminal set and that the part imports |
| Fixture upstream update | `crates/ecad/src/catalogue/fixture.rs` (`upstream`, `UPSTREAM_SQL`) | Publishes revision 2 of the LED into a fixture `build` wrote: revision 2, forward voltage 2.1 V, a new datasheet; in `Lince_Passive.kicad_sym` the LED's pins renamed (1 `K` → `CATHODE`, 2 `A` → `ANODE`) and `Sim.Pins` changed from `2=A` to `1=A 2=K` (swapped model terminals). Each edited text must occur exactly once |

## Completion check, as tests (written, not run)

`crates/ecad/tests/b114.rs` — the LED is fetched, pinned, forked, placed twice (D1, D2, both
cathodes on GND), pin 1 is mapped locally to model pin K (revision 3), the upstream update is
published and fetched:

- `a_conflicting_refresh_is_resolved_without_remapping_by_name` — the review lists pin 1's model
  pin as a conflict (pinned none, upstream A, local K), pin 2's as taken from upstream (A → K),
  Revision, Forward Voltage and the symbol file as taken from upstream, the footprint file and
  the pads not at all; both renames keep their terminals; the accept is refused while unsettled
  and nothing is written; keeping local for pin 1 alone is refused (`model pin K is mapped from
  pins 1 and 2`); keeping local for both, the preview is version `2 + local` and the accept writes
  revision 4: both instances map K and A, labels CATHODE and ANODE, both cathodes still on GND;
  the fork is pinned to revision 2 with two local differences; it saves and reopens, a damaged
  packed file is refused; a second review lists only the kept local mappings.
- `an_accepted_refresh_is_undone_as_a_new_revision` — upstream chosen for pin 1 (no problems),
  accepted as revision 4 (version `2`, no local difference), undone as revision 5: the part is
  byte-for-byte the local one again, pinned revision 1, D2's cathode still on GND.
- `stale_reviews_and_undos_are_refused` — a review made before a local field edit is refused
  (`compare again`); the local Colour field is kept local through the next refresh; an undo after
  a later local edit is refused; the resistor's package is refused as the LED's upstream.

Unit tests in `catalogue/refresh.rs`: the per-field outcomes, correspondence by number (a
renumbered pin is removed plus added, the shared name only reported), terminal ids never reused,
roles by name, the structured-key map saved as pairs.

## Laboratory showcase

The Laboratory panel's **Update a library part** button (`crates/interface/src/driver/part_update.rs`,
wired in `driver/panel.rs` beside "Parts catalogue") runs the same flow in a thread of its own on a
scratch directory and lists: the pin, the placement of D1 and D2, the local change, every review
line, the refused accept, the problem of keeping only pin 1 local, the preview, the accepted
revision with both instances' mapping, what is kept local, and the undo. Status: `Update a library
part: kept the local mapping over upstream revision 2, then undid it`.

Driver case `crates/interface/cases/workspace-114-update-a-library-part.case` (tag `workspace`,
registered in `BUNDLED`). Its unit test `the_showcase_settles_the_conflict_accepts_and_undoes`
checks the same lines. **Not run.**

| Workflow | Start | Expected visible result | Replay |
| --- | --- | --- | --- |
| Pin and fork, one local mapping | Laboratory → Update a library part | `Local fork: pin 1 model pin: pinned none → local K · document revision 3` | the case |
| Three-way review | the same run | `Review: pin 1 model pin: pinned none · upstream A · local K · conflict: choose upstream or local`; `Renamed: pin 1 renamed K → CATHODE upstream: still terminal 1, matched by its number, not its name` | the case |
| Refused, then resolved | the same run | `Accept refused: choose upstream or local for pin 1 model pin`; `Problem: model pin K is mapped from pins 1 and 2`; `Accepted as document revision 4: D1 and D2 pin 1 (CATHODE) → model pin K, pin 2 (ANODE) → model pin A` | the case, `b114` |
| Undo | the same run | `Undone as document revision 5: pinned revision 1, pin 1 (K) → model pin K, pin 2 (A) → model pin A` | the case, `b114` |

## Replay

```sh
cargo test --locked -p lince-ecad --test b114
cargo test --locked -p lince-ecad catalogue::refresh
cargo test --locked -p lince-interface part_update
cargo xtask workspace showcase <new-directory>   # the workspace cases, this one included
```

## Remaining limits

- Not compiled or run; no timing, byte or latency measurement yet (ELB.T05).
- M1.R5 asks for a Merkle search tree so a comparison costs its difference; the review compares
  flat field maps of one part (tens of fields), linear in the part's size, and the document is
  still 066's whole-design JSON revision, not the journal-backed store. The review is an overlay
  in M1.R4's sense (held over one revision, published by one edit, discarded by dropping it).
- The review is data and lines in the Laboratory; the native inspector panel with per-field
  controls, keyboard access and the shared edit-panel geometry is not built.
- Source files (symbol, footprint) follow the revision and are not forked locally; a local layer
  edits mappings and catalogue fields only. 3D and simulation model files are compared through the
  pinned and upstream closures but are not merge fields.
- Dependent products are not invalidated (no consumer of a part revision exists yet); running
  consumers' pinned inputs are untouched because nothing reads the fork but the document.
- A removed terminal still connected blocks the accept; there is no repair action yet beyond
  disconnecting it.
- A fork is a JSON payload for the persistence owner; it is not yet written to the Workspace store.
