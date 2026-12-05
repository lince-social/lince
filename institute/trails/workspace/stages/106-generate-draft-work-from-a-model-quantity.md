# Stage 106 — handoff note (agent, 2026-12-05)

Notes beside `106-generate-draft-work-from-a-model-quantity.lingua`, which agents do not edit.
Branch `stage-106`, cut from `stage-063` with `origin/stage-105` merged in (one conflict, the
panel's module doc comment, both sides kept). **Nothing here was compiled or run by the agent**;
the stage is not passed.

## What was built

The binding sits beside stage 105's operational code and reuses its exact rationals (`Q`); the
quantities come from stage 063's takeoff (`counts::Table`, kept by revision, compared with
`counts::exact::compare`). No second store, engine or quantity type.

| Part | Where | What |
| --- | --- | --- |
| Recipe | `crates/interface/src/operations/drafts.rs` | `Recipe { name, revision, items }`; `Item { name, kind: Need/Task, definition, basis: Count/Length/Area/Volume, per: Q, unit }`. Fixture `door_set_recipe` (13.X02's component-count recipe over B50): ¾ h to hang each door panel, 0.1 L of paint a m² of panel, each mounting bracket, two screws a bracket, each handle. |
| Drafts | `Drafts`, `Draft` | One draft an item: `derived` (exact amount or the reason it is missing), `manual: Option<Override>` (amount and the derived value it was set against), `note` (manual only), `source` (the takeoff revision read), `revision` (the draft revision its derived value last changed at), `accepted`. `amount()` = accepted, else manual, else derived. Needs are shown negative (`signed`). |
| Refresh | `Drafts::begin(table) -> Refresh`, `apply(refresh) -> Result<Applied, Refused>`, `cancel` | `begin` evaluates only the items whose definition's takeoff line differs from the takeoff last applied (D13.11 / M4: affected-only); `apply` writes derived values only. A refresh applies only when it is the latest begun, not cancelled, of the current recipe revision (`Refused::Superseded`, `Cancelled`, `Recipe`); a `Refresh` is consumed by `apply`, so none applies twice and no draft is made twice. `Applied` lists evaluated, added, changed, and held (accepted drafts whose derived value moved: the reconciliation delta for 107). |
| Exactness | `exact` | A count is exact; a length, area or volume enters at the nearest micro-unit (mm² for an area) and is computed with in rationals. |
| Laboratory | `crates/interface/src/driver/panel/draft_work.rs`, `panel.rs` | "Draft work" on the Quantities row (beside "Exact takeoff"): summary first (recipe and revision, source revision, draft revision, the last refresh's counts), the status, buttons "Add a panel", "Undo add", "Override paint to 2 L", "Deliver the late result", "Accept brackets", then one line a draft. "Add a panel" begins a refresh on the takeoff as it was (kept in flight as the late result), adds the panel and refreshes. "Undo add" cancels a refresh still in flight. |
| Driver case | `crates/interface/cases/workspace-106-draft-work.case`, in `BUNDLED`, tag `workspace` | Pictures `workspace-106-drafts`, `-refreshed`, `-late`. |

No codec entries: drafts are in memory (see limits).

## Completion check and what covers it

| Check | Covered by |
| --- | --- |
| Add one component and inspect the expected draft difference | `operations::drafts::tests::adding_a_component_refreshes_only_its_drafts_and_keeps_the_manual_field` (fifth panel: 2 of 5 items evaluated, `changed == [hang, paint]`, nothing added; hanging 3 → 15/4 h, paint derived 201/125 → 201/100 L; the bracket, screw and handle drafts unchanged); `the_recipe_makes_one_draft_an_item` (the first amounts, exact and signed) |
| A manually overridden field survives refresh | same test (paint 2 L with its note stands, marked as set against the older derived value; an override set while a refresh is in flight survives that refresh) |
| A late result cannot overwrite it | same test (the refresh begun before the panel, applied after the newer one: `Superseded { 2, 3 }`, drafts and draft revision unchanged); `cancelled_refreshes_and_accepted_drafts_hold` (a cancelled refresh is refused; an accepted draft keeps its amount, the refresh lists it as held) |
| Missing inputs stay visible | `a_missing_measure_is_named` (an area the takeoff does not know makes no amount and cannot be accepted) |
| Showcase | `driver::panel::draft_work::tests::a_panel_added_refreshes_its_drafts_and_the_late_result_is_refused`; case `workspace_106_draft_work` |

## Replay

```sh
cargo test --locked -p lince-interface operations::drafts draft_work
lince-interface drive crates/interface/cases/workspace-106-draft-work.case
```

Laboratory → **Draft work**: "Task Hang door panels · 3 h · derived · count of Door panel × 0.75
· …", "Need Paint · -1.608 L · derived · area of Door panel × 0.1 · …". **Override paint to 2
L**, **Add a panel**: "Task Hang door panels · 3.75 h · derived", "Need Paint · -2 L · manual
(derived -2.01 L, source moved) · …". **Deliver the late result**: "Refused: refresh 2 is
superseded by refresh 3; nothing changed." Observed: not run.

## Remaining limits

- Drafts, recipes and refreshes live in memory on the page; they are not yet Records in the
  store, so reopen and the store's receipts are not covered. Accepting marks a draft only; no
  Need, task or Transfer is posted (13.T06 and stage 107 own acceptance and reconciliation).
- Refreshes run inside the edit (M4.R4: well under a millisecond); there is no job service, so
  "in flight" is a begun `Refresh` value. Demand is the page being shown and its buttons.
- Stage 017's context is not used: Fiote does not yet run this workflow as an Agent Actor
  (13.W03's delegated part waits for 107's reconciliation commands).
- No proposed Actor assignments; no measured refresh latency.

## Least sure to compile

- `drafts.rs`: the untyped closure `item` in `door_set_recipe` (parameters inferred from the
  first call); `derive`'s `?` inside a `match` arm.
- `draft_work.rs`: the `if let (Some(late), Some(drafts)) = (self.late.take(), self.drafts.as_mut())`
  in `undo_add`; `#[allow(dead_code, reason)]` on `Basis` (the fixture uses counts and areas only).
