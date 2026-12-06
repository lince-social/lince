# Stage 105 — handoff note (agent, 2026-12-05)

Notes beside `105-preview-the-consequences-of-a-delay.lingua`, which agents do not edit. Branch
`stage-105`, cut from `main` (no providers). **Nothing here was compiled or run by the agent**:
the code, the tests and the case wait for CI and the owner's run. The stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Exact numbers | `crates/interface/src/operations/quantity.rs` | `Q`, a checked rational in lowest terms (D13.2: scenarios compute in rationals, rounding only when a number is shown); `money` for minor currency units |
| Calendar | `operations/calendar.rs` | Working weekdays and holidays from a first day; calendar days to working time and back; "Mon 14 Dec" and "Thu 24 Dec +0.15 d" |
| Accepted base and scenarios | `operations/plan.rs` | `Plan` (stocks of a resource at a location, a line with declared output, yield range and idle cost, dated receipts and orders, the pegging relations, substitutes, a horizon, a currency) checked before acceptance. `Accepted` owns the plan behind an `Arc` and the ledger: one balanced movement per opening balance; `inspect` gives movements, postings, their sum, what is available and a revision digest. `Snapshot` is a read-only handle on the shared plan; `Scenario` holds it and its own changes only (a receipt delayed by a range of calendar days): branching costs its changes, `discard` drops them. `Proposals` is the only thing the evaluator can write. Fixture `b14()` |
| Analytic timelines | `operations/sweep.rs` | Breakpoints with the stock linear between them (D13.5): a drawn stock's stock-out in closed form, a line's idle periods, its output picked by orders as soon as enough is made. A sweep resumes from an earlier timeline: kept breakpoints before a time, only later events swept, and `first_difference` of two lines' idle periods says where the output resumes |
| Preview | `operations/preview.rs` | `run` sweeps every stock, resuming from the base where given; `schedule` is a critical-path forward and backward pass with the calendar (D13.8), used for each order's pick and transport; `reached` walks the pegging graph along supplying and consuming relations only (D13.6, R0972); `cost` prices idle line days and extra lateness (D13.10); `evaluate` writes the comparison, the first limiting input, reason chains, substitutes, the cost with the earliest and latest outcomes (D13.9, two extra sweeps per side), the swept counts and the proposals |
| Laboratory | `crates/interface/src/driver/delay.rs`, a row in `driver/panel.rs` | "Delay preview": status line and lines in the Laboratory's results, the old `look` controls |
| Driver case | `crates/interface/cases/workspace-105-delay-preview.case`, in `BUNDLED`, tag `workspace` | The showcase end to end |

**Fixture B14's delay case.** From Monday 7 December 2026, Monday to Friday, Friday 25 December a
holiday, fifteen working days ahead. Mineral at the Plant: 30 t on hand, shipments S0 (20 t, Tue
8 Dec), S1 (60 t, Wed 9 Dec) and S2 (50 t, Fri 18 Dec) from Quarry A, other use 0 to 1 t a day.
Line 1 makes 8 t of product a working day at a declared yield of 0.8 (2/3 to 8/9), idle cost
1,200.00 EUR a day. Product at the Plant: 5 t on hand; orders O0 (10 t to the Depot, one day's
transport), O1 (43 t to the Harbour, two days, due Thu 17 Dec, 250.00 EUR a day late) and O2 (16 t
to the Mill, no declared transport). Spare parts at the Workshop merely relate to Line 1. Supplier
B's substitute stock is withheld; Supplier C's is not qualified. The scenario: S1 seven calendar
days late, three to nine declared.

**Expected result** (hand-computed, checked against an independent exact-fraction replay): S1
arrives Wed 16 Dec, five working days late; the Mineral holds 30 t at Wed 9 Dec and runs out on
Mon 14 Dec, a two-day gap (13.X01's `simple_input_gap_days(30_000, 10_000, 5) == 2`); O1 is picked
Thu 17 Dec and reaches the Harbour Mon 21 Dec, 2.00 working days late (earliest on time, latest
67/13 ≈ 5.15); O2 ships Mon 21 Dec, its arrival incomplete; the cost is 2,900.00 EUR (two idle
days and two late days), earliest 0.00, latest 4,242.31, marked incomplete; 4 of 7 events are
swept again (Mineral 2 of 3, Product 2 of 3, spare parts 0 of 1); the accepted ledger (3
movements, 6 postings, sum 0) has the same revision after the discard.

## Completion checks and what covers them

| Check | Covered by | Notes |
| --- | --- | --- |
| 1. Delay a shipment, compare projected stock and dates with the plan; inspect the accepted ledger after discarding the scenario | `operations::preview::tests::the_preview_names_the_limit_its_cost_and_leaves_the_ledger_alone`, `the_delay_matches_the_independent_quantity_and_calendar_case`; `operations::plan::tests::a_scenario_delays_only_receipts_and_discarding_drops_its_changes`; `driver::delay::tests::the_preview_leaves_the_accepted_ledger_unchanged`; the case | The ledger compared is the scenario's base's own, by movements, postings, sum, availability and digest |
| 2. Only events after the delayed one, for the affected resources, are swept again; the first limiting input, the cost beside the dates, earliest and latest outcomes | `preview::tests::a_delay_sweeps_again_only_what_follows_it_and_matches_a_full_sweep` (the resumed sweep's breakpoints equal a full sweep's; 2, 2, 0 events against 3, 3, 1); `sweep::tests::a_resumed_sweep_keeps_what_came_before_and_matches_a_full_one`; `the_declared_ranges_bound_the_outcome`; `an_unrelated_relation_propagates_nothing`; the case | The corners are full sweeps of base and scenario each: the resumed sweep is the nominal one |

Also tested: R0979's "changing a buffer changes the predicted stop time" and "an unrelated relation
does not propagate a shortage" (`sweep`, `preview`); the critical path's slack and a missing
duration (`the_critical_path_carries_slack_and_refuses_a_missing_duration`); the calendar's
weekends and holiday; exact rounding of money.

## Design items

- **D13.4 Scenarios as overlays** — in code for operational plans: the base is shared behind an
  `Arc` and read through `Snapshot`; the scenario keeps only its delays in a map; the evaluator
  gets `&Scenario` and a `Proposals` sink and nothing that can post. *Not on the model store:* the
  operational plan is not a `ModelStore` document (that needs new ops; none taken). Stage 105a
  binds a `ModelStore` overlay of kind Scenario to the scene.
- **D13.5 Analytic events** — in code: closed-form stock-outs per segment; a delay re-sweeps from
  the earlier of its old and new times on its stock, and the line's output from the first
  difference of its idle periods.
- **D13.6 Pegging** — in code as typed relations (supplies, consumes, relates); reason chain and
  first limiting input from one walk. Recall tracing and reconciliation targets are 107's.
- **D13.8 Scheduling** — critical-path passes with the calendar over each order's pick and
  transport. Substitution and allocation by `microlp` are not used (it is an optional dependency
  of `nucleus`, not of the interface; no qualified, disclosed substitute exists in the fixture).
- **D13.9 Uncertainty** — interval corners on lead time, yield and consumption: two more sweeps of
  each side; no probabilities.
- **D13.10 Prices** — idle cost and late penalties in exact minor units, rounded only when shown;
  an undeclared price or an unknown date makes the cost incomplete and says which.

## Remaining limits

One line, no chained lines; orders only on a line's output; one kind of scenario change (a
receipt delayed); the ledger holds opening balances only (stage 104's postings are on another
branch). Native forms and tables, a dependency graph view and a time plot (R0978) are not built:
the Laboratory lists the results.

## Unverified

Everything compiles only in CI. Places I am least sure of:

- `operations/preview.rs`: `continue` from inside `let resume = match base { … }` in `run`; the
  or-pattern `(Err(why), _) | (_, Err(why))` over a temporary tuple in `cost`; the let-chain in
  the limiting-input loop.
- `operations/sweep.rs`: the change-point loop in `made` (borrow of `t` copied into `since`).
- `operations/plan.rs`: dead-code lints on fields read only through display and `Hash`.
