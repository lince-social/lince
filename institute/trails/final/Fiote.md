# Fiote

[Final](README.md) · [Workspace trial](Design.md#acceptance) · [Workflow](../../../.github/workflows/fiote.yml) · [Replay cases](../../../crates/interface/verification/fiote/)

## Installed build

- [ ] Decline Demeter placement. Check the reply, unchanged canvas and cancellation of later tool calls.
- [ ] Undo after switching tabs. Verify that editing or resizing still blocks Undo.

<a id="pairing-check"></a>

- [ ] Check both MCP exports at 107, 108 and 211 bytes. Force a listener error, reconnect and revoke access.
- [ ] In both clients, distinguish a cancelled Command from a failed one. Check that a stale Protein reading becomes current after retry.

<a id="remaining"></a>

## Live checks

- [ ] Switch provider accounts. Check defaults, thread overrides, retired models and a single retry with **Ask again**.
- [ ] Test Ollama [placement](../../../crates/interface/verification/fiote/live-placement.case.in), [list](../../../crates/interface/verification/fiote/live-list.case.in) and [restart](../../../crates/interface/verification/fiote/live-list-reopen.case) with a tool-capable model. Verify that printed JSON triggers a warning and no action.
- [ ] Use a signed-in ACP agent without a custom adapter. Edit files and Records, resume the session and run both project tests.
- [ ] Complete the [signed-in Organ co-editing trial](Design.md#acceptance).

<a id="call-checks"></a>

- [ ] On real devices, check voice recognition, playback, two-party calls, camera and screen sharing, consent, privacy and Fiote handoffs.

<a id="personal-workflow"></a>
