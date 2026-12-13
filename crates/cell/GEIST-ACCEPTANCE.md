# Geist verification record

The [active plan](../../institute/trails/Geist.lingua) lists the remaining work. Each entry below describes what was observed and the limits of that evidence. Retain all points in the plan with their original fixtures, assertions and versioned examples. The current coding pass has no build, test or timing verdict. Entries below belong only to the revisions shown.

## Completed checks

| Scope | Revision | Evidence | Result |
| --- | --- | --- | --- |
| Product compilation | `cb0f6660c` | [Actions build](https://github.com/lince-social/lince/actions/runs/49041077708) | Linked the Linux desktop and Facade, worker and selected test programs. Checked the headless configuration and mobile preview. The later standalone reference link failed. |
| Database compatibility | `93af70185` | [Local populated upgrade](../store/tests/geist_upgrade.py) | Applied all 52 prior migrations and 0053. Verified retained ancestry, consumer progress, event immutability, trigger delivery, rollback, integrity and foreign keys. |
| Example provider protocol | `93af70185` | [Local Unix socket exercise](../laboratory/tests/geist_provider.py) | Verified private socket permissions, framed predictions and decisions, continuation into epoch two, deterministic retries, and refusal of another task's checkpoint and an unknown request. |

## Reading the results

The standalone checks use isolated data. The provider result covers the shipped Python example. A successful training and deployment through a Cell requires the separate headless journey. Hardware timing requires the specified reference host and workload.

The [combined runner](../laboratory/tests/geist_product.py) records the exact revision, individual Rust case verdicts and log digests. The full run retains the worker matrix with the tested authority, input and trace digests, seed, elapsed time, expected values, tolerances and outcomes for each trial. Review the measured rows before closing a point. A passing protocol test may contain an infeasible design or a controller that missed its target.
