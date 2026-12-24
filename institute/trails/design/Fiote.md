# Fiote · Deferred checks

[Final plan](Final.md#plan) · [Current Fiote checks](Final.md#fiote-round) · [Field guide](30-Direction.md) · [Open checks](#remaining) · [Calls](#call-checks) · [Personal workflow](#personal-workflow) · [Evidence](#results)

Fiote is ready for day-to-day use. Resume a check when its account, project or device is relevant. All can wait while the [shared design work](Design-System.md) proceeds. Reopen implementation work only for a concrete failure or an agreed change.

<a id="remaining"></a>

## What still needs a real session

- [ ] **Co-edit a component.** Fold this into the [Organ session](Final.md#acceptance). With the intended signed-in model, create two notes and a grouped sketch beside the original, edit one note and move a piece by hand, then request a second change. Verify the result on the canvas, save, add a copy, reopen and try each control independently. Check interruption, stale edits and selective undo. Record any manual repair.
- [ ] **Repeat the failed live list revision.** Use the [list](evidence/fiote/live-list.case.in) and [reopen](evidence/fiote/live-list-reopen.case) with a real local model. Keep the human edit “Oat milk” while changing Apples and its button to Pears and Buy pears. The earlier model made the right edits, tried to undo the human change and ended with a misleading failure. Record actual edits, time to the final reply, any extra writes, button targets and the result after restart. A stopped retry loop alone does not establish success.
- [ ] **Check account recovery.** Browser sign-in, model selection and conversation worked for the owner. On the next real account change, verify the saved model after restart, the new thread’s choice and the older thread’s override. If the service rejects a retired model, check that repairing it and choosing **Ask again** reuses the original message once. Repeat with a non-OpenAI service when available.
- [ ] **Compare coding on real projects.** In disposable copies of Lince and another repository, give native Fiote and an installed, authenticated agent the same investigation and small change. Confirm the chosen account, folder, model, repository instructions and grants after restart. Compare a read-only refusal, the patch, command output, failed test, fix and rerun. A neighboring thread must retain its own access. Capture only redacted results.
- [ ] **Verify interruption and recovery.** Compare explicit Stop and Cell shutdown during a real turn. Check a pinned thread after restart, the pending question and the last tool result. Confirm a cancelled or superseded result cannot replace newer work.
- [ ] **Check the last recipient at narrow widths.** On the next desktop review, open **New thread → To** with enough entries to fill the menu. Verify the last label is fully painted and clickable at its bottom edge. Check a second press and Escape, then return to the draft by keyboard.

**Idea for a later coding review.** If a Fiote stops after editing, compare the requested outcome with the actual diff and test results. Consider separate controls for model reasoning effort and how far to take the task. Keep proof of testing, permission to push and spending limits explicit. No new settings have been chosen.

<a id="pairing-check"></a>

## External clients and automation

- [ ] **Pair clients from the UI.** In a disposable Unix Cell use **Settings → MCP** to pair Codex with unmodified **Copy TOML** and a second client with **Copy JSON**. Check the keyboard path and the exported runtime directory. Verify a real write and readback, a repeated request with one receipt, stale reads after restart, restricted access, reconnect and live revocation. Keep credentials, prompts and tool contents out of evidence.
- [ ] **Exercise a full test round.** Have paired Codex and native Fiote set up a harmless Command, Frequency and Karma Rule in disposable data. Observe the same Protein status through pending, success, failure, cancellation and retry. Check that invalid output invalidates the current reading, restricted grants hold and a repeated request never launches another copy.

<a id="personal-workflow"></a>

### Personal workflow · Separate installation decision

When the owner wants this installed, agree on the checkout, execution Cell, suites, artifact source and timeout. Reuse existing Records and rules. Keep this configuration local to that installation. Identify every attempt by revision, run and attempt number. Retain earlier evidence and stop polling completed checks.

A check at **0** is pending, **1** means passed with evidence and **−1** means failed, blocked or inconclusive. The parent stays at zero until every required check ends. Then publish one result in Protein with evidence links and a way to pause the rules. Verify a failed round and retry before relying on the automation. The owner decides when to call the agent back.

<a id="call-checks"></a>

## Voice and calls · When devices are available

- [ ] **One device.** Check microphone level, audible playback, Stop, leaving the page and withdrawing voice permission. Compare Phonon-2 and the two Moonshine sizes for local recognition, name and alias detection, pauses, false activations, follow-ups and silence.
- [ ] **Two devices with disposable participants.** Test invite, refusal, late join, withdrawal during a reply and rejoining. Verify playback stops and temporary context clears. Check mute, video, sharing and Leave independently. Try spoken input, chat, spoken replies and silent notes. Check overlap, interruptions, no playback feedback and explicit transcript saving.
- [ ] **Multimodal and handoffs.** Try local and cloud endpoints for audio over HTTP and Realtime, missing credentials, cancellation and timeouts. Check camera and screen sharing separately. Disabled inputs, private instructions, personal history and tool grants must stay out of calls. With three Fiotes, check opt-in handoffs, ambiguous names and cycles. Inspect what the recipient actually received.

<a id="results"></a>

## Evidence and how to resume

On 23 December 2026, revision `2594d1f15` passed [six Fiote jobs](https://github.com/lince-social/lince/actions/runs/51439885826), the [desktop trial](https://github.com/lince-social/lince/actions/runs/51439893210) and the [release build](https://github.com/lince-social/lince/actions/runs/51439888770). The desktop reports show 31 of 31 logic and 68 of 68 rendering cases passing. A local desktop run with a scripted provider selected a project, created a Python file, ran a failing test, fixed it and passed the rerun. Real model and device checks remain distinct.

Use [the workflow](../../../.github/workflows/fiote.yml) for matching examples, reports and the desktop bundle. [Native cases](../../../crates/interface/cases/), [visual checks](evidence/fiote/) and the [control inventory](../../../crates/fiote/tests/castle_ledger.rs) retain the regressions. The [previous specification and run log](https://github.com/lince-social/lince/blob/2594d1f155ede631708fc8840a3d102e1355eeea/institute/trails/design/Fiote.md) contains the original F1–F4 requirements, “Where everything goes”, measurements and detailed reproductions.

When closing a check, retain the revision, model or device, expected and observed result, and smallest safe reproduction. Remove the completed entry from this list. Leave blocked steps with their missing prerequisite.
