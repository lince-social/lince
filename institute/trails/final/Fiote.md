# Fiote

[Final](README.md) · [Field guide](../design/30-Direction.md) · [Workflow](../../../.github/workflows/fiote.yml) · [Replay cases](../design/evidence/fiote/)

## Desktop verification

- [ ] Review the [optimized desktop trial](https://github.com/lince-social/lince/actions/runs/51629499456) and [release](https://github.com/lince-social/lince/actions/runs/51627495440) for `0ee4fe5bb`. Compare the packaged behavior with the [matching Fiote checks](https://github.com/lince-social/lince/actions/runs/51627501175). Check the last recipient at narrow widths, repeat press, Escape, return to the draft, failed sign-in recovery and project permissions across threads.

<a id="remaining"></a>

## With a real model

The [Organ pilot](Design.md#acceptance) covers signed-in co-editing for both Fiote and Design.

- [ ] **Repeat the owner's placement request.** In a disposable workspace with the signed-in Development Fiote, try “put on the right of this fiote sand the demeter sand”. For a local model, use the [Ollama placement case](../design/evidence/fiote/live-placement.case.in). Check that inspection reaches the permission prompt and the reply matches the canvas. A grant should place one working Demeter immediately right of the thread without overlap or rearrangement. Retry should leave one copy, Undo should remove only that copy and refusal should change nothing. If “Send only the fields for one operation” recurs, retain the operation and unexpected field names only. Check that the correction is actionable and identical failures stop.
- [ ] **Repeat the failed live list revision.** Use the [list](../design/evidence/fiote/live-list.case.in) and [reopen](../design/evidence/fiote/live-list-reopen.case) with a real local model. Keep the human edit “Oat milk” while changing Apples and its button to Pears and Buy pears. Record actual edits, time to the final reply, any extra writes, button targets and the result after restart. A stopped retry loop alone does not establish success.
- [ ] **Check account recovery.** On the next real account change, verify the saved model after restart, the new thread’s choice and the older thread’s override. If the service rejects a retired model, check that repairing it and choosing **Ask again** reuses the original message once. Repeat with a non-OpenAI service when available.
- [ ] **Compare coding on real projects.** In disposable copies of Lince and another repository, give native Fiote and an installed, authenticated agent the same investigation and small change. Confirm the chosen account, folder, model, repository instructions and grants after restart. Compare a read-only refusal, the patch, command output, failed test, fix and rerun. A neighboring thread must retain its own access. Capture only redacted results.
- [ ] **Verify interruption and recovery.** Compare explicit Stop and Cell shutdown during a real turn. Check a pinned thread after restart, the pending question and the last tool result. Confirm a cancelled or superseded result cannot replace newer work.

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

## Later decision

If a Fiote stops after editing, compare the requested outcome with the actual diff and test results. Consider separate controls for model reasoning effort and how far to take the task. Keep proof of testing, permission to push and spending limits explicit. No new settings have been chosen.
