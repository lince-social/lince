# Lingua workspace acceptance

The merge gate is a clean run on the integrated branch plus a review of each row against [the plan](plan.md). A passing package run on an earlier revision is regression evidence only. A skipped or unmeasured case stays open.

| Gate | Cases to demonstrate | Test sources and current evidence | Integrated result |
|---|---|---|---|
| A. Common Actions | Equivalence and attribution for UI, Geist, Karma, Fiote and file color changes. Denial for each. One commit per gesture and settled setting. No echo. | Engine canvas, desktop Geist coverage, desk, workspace declaration, cell geist_karma | Open |
| B. Authority | Reject substituted slots, expired reviews, cancelled sessions, inactive workspace, protected controls, stale owners, unauthorized batch members and revoked receipt reads. | Engine canvas, desktop desk access, Geist, transport native | Open |
| C. Authored behavior | Edit, rearrange, detach, undo, reopen and copy a note and its toggle. Preserve identity, event count and later human text. Reject cycles and hidden links. | Nucleus canvas_authoring, component composition, desk | Open |
| D. Record effects | Preview overlap and stale cases. Never write on replay, cancellation, undo or partial rejection. Interrupt before and after Record commit, lose replies and revoke access. | Engine area_transition, Dynamics, desktop adapter, journal | Open |
| E. Persistence | Capture every declared owner, state and geometry. Test foreign apps, private omissions, unsupported fields, themes, rules, views and owner-managed assets. | Nucleus workspace_declaration, desktop checkpoint and factories | Open |
| F. Reconciliation | Disjoint and competing edits. Check malformed, missing and replaced sources, disk errors, compaction, interrupted part swaps, root escapes and idle saves. | Desktop checkpoint, journal, engine file_sync | Open |
| G. Lifetimes | Distinguish durable and temporary history. Exercise discard, restart, Keep, export and backup. Verify no grants or credentials travel. | Journal, desktop recovery, owner_backup, module_transfer | Open |
| H. Portable setup | Resolve named inputs with local approval, repeat setup, preserve overrides, import split projects atomically and restore on a fresh device. | Nucleus workspace_declaration, Sync Castle import, cell backup | Open |
| I. Live presentation | Check inheritance, reset, bounded caches, manual priority, expiry, revocation, repeated events, cancellation and profile authority. | Theme switch, cell geist_karma, engine karma_geist | Open |
| J. Collaboration | Host validation, filtered guests, proposal and review, revocation, stale authors, redaction, reconnect, duplicates, rollback and catalog independence. | Engine workspace_sync, workspace_crash, transport workspace_live, Sync Castle | Open |
| K. Performance | Compare optimized runs at 10, 100, 1,000 and 10,000 placements with main on the same hardware. Check frame p95/p99 and receipt p95 within 5%, next-frame gesture feedback, background file work, no unrelated invalidations and journal volume. | Controls costs, desktop history, release probes | Open |
| L. Integration | Compile and run affected packages on updated main, review failures and ignored tests, inspect the final diff and remove temporary integration resources only after passing. | Manual Stage checks on the branch | Open |

Earlier desktop [Stage checks](https://github.com/lince-social/lince/actions/runs/52012420223) passed 2,836 tests with 50 ignored across 89 targets. The separate [engine run](https://github.com/lince-social/lince/actions/runs/52013122431) still needs a repeat of the fixed-port shutdown test. Neither run covers the subsequent integration.
