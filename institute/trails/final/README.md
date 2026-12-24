# Final

Open work across Lince. Start with the next feature that has results or a check you can run. Keep each task on its feature page and remove it once verified. Keep evidence in the corresponding reports, test cases or revision history.

## Rotation

| Feature | Next evidence | Needs a person, equipment or a decision |
|---|---|---|
| [Fiote](Fiote.md) | Placement feedback, Undo and MCP pairing | [Live models and projects](Fiote.md#remaining), [external clients](Fiote.md#pairing-check), [calls](Fiote.md#call-checks) and [installation](Fiote.md#personal-workflow) |
| [Design](Design.md) | [Sync Castle live review](Design.md#sync) and shared desktop suite | [Organ pilot](Design.md#pilot) with the [signed-in workspace trial](Design.md#acceptance), then [other components](Design.md#sequence) |
| [Geist](Geist.md) | One complete integration attempt and four verified receipts | Display timing belongs to Park |
| [Ailuros](Ailuros.md) | Reconcile the full test and release round | [Five measurements](Ailuros.md#ailuros-measurements) and [physical trials](Ailuros.md#physical-trials) |

[Longer-term ideas](Later.md) collect the remaining hardware, interaction, simulation and handbook proposals outside the rotation.

**[Park](Park.md) comes last.** Leave all Park builds, scheduling and measurements on hold until the owner explicitly asks.

## One feature at a time

1. **Collect before building.** Read the last completed jobs, local logs and available binaries. Match the revision, attempt, profile and features. Reuse a matching binary for any remaining scenarios. Keep the first failure alongside retries.
2. **Take the next ready feature.** After Fiote, visit Design, Geist and Ailuros in turn. Skip a batch that already has the required check or binary underway. On the next pass, pick up completed failures before starting new work. If only a subset is running, continue independent checks.
3. **Group fixes by cause.** Reproduce failures in disposable data, keep testing unaffected routes and compare the result with the expected behavior. Record the smallest regression case. Repair agreed issues together and flag choices that need the owner.
4. **Push and switch.** Record the commit, local results, workflow links, outstanding evidence and next action on the feature page. Start the missing checks on that commit. While they run, switch to the next ready feature. If every remaining batch is waiting, leave the next action on each page.
5. **Close on evidence.** A skipped case, an earlier binary or a green build alone leaves its check open. Credit a shared result to both features only when it covers the same behavior on the same revision. Reopen regressions against the original requirement.

## Reference material

The [design system](design/Design-System.md), [review glossary](design/Review.md), [component index](design/31-Index.md) and [Fiote guide](design/30-Direction.md) describe how to review the interface. The [Ailuros specification](ailuros/Ailuros.lingua) and [delivery contract](ailuros/Delivery.lingua) supply the test inventory. [Geist acceptance](../../../crates/cell/GEIST-ACCEPTANCE.md) defines the evidence required for the audit.
