# lince-trust: hand-off

## What it is

The Trust Castle on the content core: the port of `crates/interface/src/native/trust_castle*` (port-chunks.md, chunk 3, 10 files). One component, `Kind::Castle`, installed by the Program with `Trust::install` and built by `Trust::builder`. It depends on `lince-content` and `lince-controls` only.

| Where | What |
| --- | --- |
| `src/form.rs` | what the user typed and chose: `TEXTS` and `FLAGS` name each text and choice once, `T` and `F` index them on both sides; conditions (`Rule`), the values the Cell gave (`Lists`); a form and a patch as JSON |
| `src/runs.rs` | the contract with the adapter: `TrustRun { what, arg, form }`, `What` (59 questions), `Answer` |
| `src/snapshot.rs` | a reply kept as it came, long texts in pages (the old file, as it was) |
| `src/state.rs` | a castle's kept state: texts, choices, conditions, replies, the question under way, the remote job; `Opening` |
| `src/ui.rs` | the panel, the header, the tabs, the shared controls (a choice, a part, a pager, the conditions) |
| `src/sections.rs`, `src/remote.rs`, `src/results.rs` | the nine sections' controls, asking around, the result below the section |
| `crates/interface/src/trust.rs` | the Program's side: the kind `trust.castle`, the store entry, `declare`, the two events |
| `crates/interface/src/adapter/trust.rs` | the adapter's answers: the backend's requests built from the form, replies shaped, asking around followed |

`PARITY.md` has every capability, built, changed or dropped.

## State

**Written and compiled only** (`cargo check --tests` of the crate and of `lince-interface`), by the owner's order of 28 November: nothing has run, no test has run, nothing was measured. Tests are written beside the code: `form`, `runs`, `snapshot`, `state`, `ui` in the crate; `trust.rs` and `adapter/trust.rs` in the Program.

## How it works

- **Every question is a run** (`World::run`): `State::ask` sends `TrustRun::spec()`, one at a time, and reads the answer in `State::receive` by its `kind`. Stop is `World::stop`. An answer for an older draft is dropped by a generation count.
- **The adapter builds the backend's request from the form** (`adapter/trust.rs`, `plan`): the component holds no backend type. Where a reply fills fields, the adapter answers with a patch of the form (`"form"`), which `State::apply_patch` takes.
- **Asking around** is the one run that reports as it goes (`What::RemoteStart`, `ask_around`): Start, then the job asked once a second, each state the run's partial result, until the job rests. `State::wire` follows that run in the castle's kept scope, so it is followed whether or not the panel has rows. A run that ends any other way makes the Cell forget the job (`ForgetJob`).
- **Rows**: one section at a time has rows (`ui::part` on `State::section`); the result below it is built from the newest reply and the page shown.

## Build

```
nix develop .#interface -c env CARGO_TARGET_DIR=$PWD/target/next-trust CARGO_BUILD_JOBS=2 .agents/reports/interface-architecture/tools/cargo-guarded.sh life check -p lince-trust --tests
nix develop .#interface -c env CARGO_BUILD_JOBS=2 RUSTC_WORKSPACE_WRAPPER=$PWD/.agents/reports/interface-architecture/tools/lince-rustc-wrapper.sh .agents/reports/interface-architecture/tools/cargo-guarded.sh life check -p lince-interface --bins --tests
```

## Waits on the backend

- **Progress and a prompt Stop inside one analysis.** `AnalyzeQuery`, `ContactPaths`, a claim check and `Remote::Verify` are single engine actions: the adapter awaits them inside the run's task, so Stop ends the wait at the action's next await, and no progress comes until the answer. The engine would have to report steps (as `karma_preview::with_progress` does for a Simulation) for a bar.
- **A session change.** The old panel cleared everything on `SessionAuthenticated` or a lost connection (T12). The new program has no such signal to components.
- **Mutations are not journaled.** Signing, importing, policies and "Stop this serving approval" go straight to `engine.act` from the run, as the old panel's `ClientMessage::Act` did; they are not in the adapter's journal of typed mutations, so there is no "Saved locally · syncing…" for them and no undo.

## Left to do

1. **Run it.** The first run should open a castle from the store, see the identity choices arrive, and make one analysis. The JSON field names the panel reads from replies are the old panel's; the lines that replaced a decoded backend type (a claim's statement line, the recipe review, `sections::provenance`) read serde's names and were not seen against a real reply.
2. **The buttons that open a castle from other components** emit `lince_trust::OPEN` ("trust-open") with `Opening::to_text()` as `Arc<str>`. They belong to the components that show them and are not written yet:
   - a Person's or Organ's Record view: "Inspect permitted Transfer experience" (`Opening::Subject`);
   - a profile's claim: "Inspect and independently check this claim" (`Opening::Claim`, the document's JSON);
   - Organ identity: "Compare or recover Organ owner identity" (`Opening::OrganRoot`);
   - a receipt, a contact or a claim Record: "Review minimal evidence sharing" (`Opening::Serving`);
   - the Operation or a settings panel: "Trust and contact paths" (the store entry "Trust" covers it today).
3. **Protocol tests** against the panel (`StageDouble`), one per PARITY line, when tests may run.
4. **Measure** an analysis of a large reply: the result is built as rows 64 per page per list; a long JSON page is one label of up to 4,096 characters.

## Decisions

- The form travels with every question (a few kilobytes of JSON): the adapter is stateless, and a reply can be checked against exactly what was asked.
- The component reads replies as JSON and never decodes a backend type; what needs one (a hash, canonical bytes, a recorded number, a query loaded into fields) is the adapter's.
- A claim check is kept under the whole form (PARITY T95), not under hashes the component cannot compute.
- No field ids are used (the range 420–459 is free): the castle shows replies, never Record cells.
