# Stage 111 — handoff note (agent, 2026-12-05)

Notes beside `111-start-a-tour-and-take-back-control.lingua`, which agents do not edit. Branch
`stage-111`, cut from `main` (provider 044 is there). **Nothing here was compiled or run by the
agent**: the code, the tests and the case wait for CI and the owner's run. This optional stage is
not passed.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Views | `crates/interface/src/tour.rs` | `Atlas`: the Showoff room's subjects with their parents, access (public, private, offline) and admission bytes, and revocations; it implements stage 044's `Views` (available, inside, surroundings), so the tour uses 044's `Navigation` and nothing else to move |
| Tour | same | `Plan` (route, dwell, transition, reduced motion, demand cap) and `Tour`: the next target is chosen among the route's subjects available at that moment, never the one it is on; each step is one Enter or Surroundings scale transition, completed by `Navigation` only when the transition ends; reduced motion makes them immediate. The demand of a transition is its target and at most two declared neighbours (044's `prefetch`) inside the cap. `take_control` cancels a transition in flight (the navigation stays where it was), pauses and releases demand; idle time never resumes it, only `resume`. `return_to_start` walks back the navigation history (or repairs from the saved start) and releases all demand. A permission change under the current subject stops the tour and repairs the view. `next_wake` is none when paused, stopped or done |
| Laboratory | `crates/interface/src/driver/tour.rs`, a row in `driver/panel.rs` | "Start tour", "Start tour, reduced motion", "Advance 0.5 s" (the tour's clock, stepped so each state is seen), "Take control", "Resume tour", "Return to start"; lines for target, visited, skipped (a private subject is not named), demand, camera actions and wake-ups, and writes |
| Driver case | `crates/interface/cases/workspace-111-tour-and-takeover.case`, in `BUNDLED`, tag `workspace` | The completion check end to end |

## Completion check and what covers it

| Check | Covered by | Notes |
| --- | --- | --- |
| Interrupt the tour during a scale transition, return to the starting subject and inspect demand cleanup; private or missing content cannot become the next target | `tour::tests::interrupting_a_transition_returns_to_the_start_and_releases_demand`; `private_offline_and_revoked_subjects_never_become_the_next_target`; the case | Demand is the tour's leases; after Return: none, and no wake-up |

## Design items

- **DEX.5 Budgets** — entering and leaving the tour writes nothing (it has no write path); paused,
  stopped or done it asks for no wake-up; its demand is capped and released on interrupt and
  Return.

## Remaining limits

The tour drives 044's navigation state, not a desktop camera (044's own camera integration is
pending); the clock is stepped by a button rather than the kernel's timer; frame, input and
transition latencies are not measured. Activity-following ranking (AUTO.T01's second strategy)
is not built. No codec change.

## Unverified

Everything compiles only in CI. Places I am least sure of: `tour.rs`'s mutual recursion between
`choose`, `hop` and `arrive`; the closures coerced to `fn(&mut Session)` in `driver/tour.rs`
borrowing `s.tour` mutably beside `s.atlas`.
