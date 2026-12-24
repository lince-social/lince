# Fiote

[Final](README.md) · [Field guide](design/30-Direction.md) · [Workflow](../../../.github/workflows/fiote.yml) · [Replay cases](design/evidence/fiote/)

## Desktop fixes to review

- [ ] **Placement refusal.** Declining the final Demeter placement leaves the canvas untouched, but Fiote replies that it could not verify an edit. In `crates/fiote/src/runtime.rs` distinguish refusal from an unverified write. Check both messages and the resulting canvas.
- [ ] **Undo after navigation.** Place Demeter, visit Foods / prices and undo the placement. The active tab currently changes the fingerprint in `crates/interface/src/canvas_host/desk/edits.rs`. Allow Undo after navigation while protecting actual user edits. Test both cases.
- [ ] **MCP socket length.** A 107-byte Linux socket path worked. At 108 bytes the listener failed and pairing still showed success. Resolve a short private endpoint consistently in Lince and both client exports. Show the listener error and a recovery action. Keep both boundary tests.

<a id="remaining"></a>

## With a real model

The [Organ pilot](Design.md#acceptance) covers signed-in co-editing for both Fiote and Design.

- [ ] **Account replacement.** Verify the saved default, existing thread override and new thread after changing accounts. If a provider retires a model, repair the selection and check that **Ask again** reuses the original message exactly once. Repeat with a second provider when available.
- [ ] **Local tool calls.** The small Ollama model returned JSON in chat without requesting a tool. Run the [placement](design/evidence/fiote/live-placement.case.in), [list](design/evidence/fiote/live-list.case.in) and [restart](design/evidence/fiote/live-list-reopen.case) checks with a more capable local model. Report when no action ran. Never execute chat text as a tool call.
- [ ] **Installed coding agent.** Verify an unmodified, supported ACP bridge with a signed-in agent. Check file and Record edits, session resume and the two project tests without the temporary adapter. The registered Codex launcher requires Node.js, which Lince rejects.

<a id="pairing-check"></a>

## External clients and automation

- [ ] **Cancelled and stale readings.** Pausing the Rule while its Command is queued prevents launch. Both clients report a failure, and the Protein Record retains the last good quantity. Distinguish a skipped launch from a process error and show when the retained value is stale. Check that resuming restores a current reading in both clients.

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
