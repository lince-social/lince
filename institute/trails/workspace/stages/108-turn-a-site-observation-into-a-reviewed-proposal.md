# Stage 108 — handoff note (agent, 2026-12-05)

Notes beside `108-turn-a-site-observation-into-a-reviewed-proposal.lingua`, which agents do not
edit. Branch `stage-108`, cut from `stage-105` (provider 105); provider 103's corridor is on main
(merged before this branch was cut). **Nothing here was compiled or run by the agent**: the code,
the tests and the case wait for CI and the owner's run. The stage is not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Observations | `crates/interface/src/operations/civic.rs` | `Observation`: category (accessibility barrier or maintenance), source, reporter (private), station and offset on stage 103's corridor, what it says, an evidence reference (private), the day the source gives and the day received, confirmed or not (R0944, R0945). Fixture: three reports of one broken kerb ramp (two residents, one inspector) and one of a missing drain grate at station 60 m, where the corridor's survey has its gap |
| Issues | same | `group`: one kind, one side, within 5 m of an issue's first report: duplicates share an issue (R1041) |
| Proposal and review | same | `review`: the proposal's change and declared quantity (the ramp's concrete from a declared recipe, exact: 0.324 m³; 210.60 EUR at a declared 650.00 EUR/m³). The Roads department accepts it as a reviewed proposal when the corridor's survey covers its station; when it does not, it requests evidence (a survey) and the estimate stays incomplete. Approval approves neither spending nor execution (R1042): the follow-ups go to stage 105's `Proposals` sink, not sent |
| Publication | same | `Cell`: a cube-face cell of the point (face of the largest axis, row and column at level 30) and `truncated` to a coarser level; the corridor's local frame is placed by a declared geographic origin (a plane approximation near it). A visitor sees category, review status, the cell at level 10, and a report count only when at least three reports share it (D14.4's minimum group size); a public aggregate per cell under the same rule. Reporters, evidence, exact stations and offsets and source days are the reviewer's |
| Corridor | `crates/interface/src/driver/corridor.rs` | `Corridor`, its parse, pose, elevation, ground and quantities, and `INITIAL` made `pub(crate)` for the civic workflow; nothing else changed |
| Laboratory | a button in `driver/panel.rs` | "Site issue", beside "Delay preview": status line and lines in the Laboratory's results |
| Driver case | `crates/interface/cases/workspace-108-site-issue.case`, in `BUNDLED`, tag `workspace` | From the reviews and the two views down to the source observations |

## Completion checks and what covers them

| Check | Covered by | Notes |
| --- | --- | --- |
| Follow a corridor issue from source evidence to the reviewed proposal; compare a reviewer's view with a restricted visitor's; inspect the accepted quantities | `operations::civic::tests::duplicate_reports_share_an_issue`, `a_covered_place_is_accepted_and_a_survey_gap_asks_for_evidence`, `a_public_cell_is_a_truncated_finer_cell`, `the_visitor_sees_permitted_fields_and_the_reviewer_the_evidence` (no reporter, evidence reference or station in any visitor line); the case | The accepted quantities are the corridor's cut, fill and unknown length before and after the review |
| Once every contributing stage has passed, replay the composed workflows (13.P02) | Not done | It waits for 104, 105 and 103 to pass |

## Design items

- **D14.4 Public aggregates** — minimum group size of three and cells; the coarse public place is
  a truncated cube-face cell id. The cell scheme is this module's own face-and-grid projection,
  not S2's Hilbert numbering.

## Remaining limits

Observations are a fixture, not native forms; the review is decided by the declared rule (survey
coverage), not by a reviewer's input; there is no reconnect or late/duplicate source handling here
(13.M04 is stage 109's and the join's). Material availability for the proposal is not previewed
against stock.

## Unverified

Everything compiles only in CI. Places I am least sure of:

- `operations/civic.rs`: `cells.iter_mut().find(|(c, _)| *c == cell)` binding modes; the slice
  pattern over `INITIAL.split('|')`; the casts in `Cell::of`.
- The cell numbers (`F4/L10/205-995` for both corridor places and for the origin, two places 20 m
  apart sharing it) come from an independent floating-point replay of `Cell::of`; both indices
  sit well inside the cell (205.03 and 995.6 at level 10), so libm differences cannot move them.
