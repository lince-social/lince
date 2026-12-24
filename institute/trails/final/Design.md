# Design

[Final](README.md) · [Primitives and Laboratory](design/design-primitives.md) · [Fiote](#fiote) · [Display checks on hold](Park.md#park)

## Work that can start independently

Keep established actions, shortcuts, permissions and saved state. Resolve a reproducible defect before asking anyone to compare compositions. The [review criteria](design/design-primitives.md#adoption) apply to each batch.

<a id="sync"></a>

### Sync Castle · live review

Start in the [sync list](../../../crates/sync/src/castle.rs). Find a project, identify the Records and destination, then tell whether the next edit will propagate. Use **+** to compare personal and named folders with the installed plugin choices. Use the menu for general settings, activity and one-time work.

- [ ] In the desktop build, inspect a real conflict, copy its path and open Activity. Return to a selected source, then check the folder picker and keyboard navigation at the normal 520 × 540 size and a narrow width.
- [ ] Observe whether the status, pause action, removal warning and history controls are clear without guidance. Record only concrete problems after comparing with the [headless checks](../../../crates/sync/src/castle/tests.rs).

<a id="design-round"></a>

### Shared desktop verification

- [ ] Check [release desktop](https://github.com/lince-social/lince/actions/runs/51619628409/job/159551964116) for `5293c0627` against the [suite order](../../../.github/test-linux.sh). Require all five suites, including the Advanced button keyboard path in Fiote and the color error label in Laboratory. Reproduce failures with the [matching release](https://github.com/lince-social/lince/actions/runs/51619621800).

<a id="fiote"></a>

## Fiote

[Workflow](../../../.github/workflows/fiote.yml) · [Replay cases](../../../crates/interface/verification/fiote/)

### Installed build

- [ ] Decline Demeter placement. Check the reply, unchanged canvas and cancellation of later tool calls.
- [ ] Undo after switching tabs. Verify that editing or resizing still blocks Undo.

<a id="pairing-check"></a>

### MCP clients

- [ ] Check both MCP exports at 107, 108 and 211 bytes. Force a listener error, reconnect and revoke access.
- [ ] In both clients, distinguish a cancelled Command from a failed one. Check that a stale Protein reading becomes current after retry.

<a id="remaining"></a>

### Live checks

- [ ] Switch provider accounts. Check defaults, thread overrides, retired models and a single retry with **Ask again**.
- [ ] Test Ollama [placement](../../../crates/interface/verification/fiote/live-placement.case.in), [list](../../../crates/interface/verification/fiote/live-list.case.in) and [restart](../../../crates/interface/verification/fiote/live-list-reopen.case) with a tool-capable model. Verify that printed JSON triggers a warning and no action.
- [ ] Use a signed-in ACP agent without a custom adapter. Edit files and Records, resume the session and run both project tests.
- [ ] Complete the [signed-in Organ co-editing trial](#acceptance).

<a id="call-checks"></a>

### Calls and devices

- [ ] On real devices, check voice recognition, playback, two-party calls, camera and screen sharing, consent, privacy and Fiote handoffs.

<a id="in-lince"></a>
<a id="desk"></a>

## With the owner

Start with one real task and no hints. Keep the original intact. Put two editable notes, a grouped alternative and the conversation beside it. Compare the same state, size, language and theme. Record the first wrong turn, consequence, smallest proposed change and what would disprove it.

<a id="pilot"></a>

### First session · Organ Castle

- [ ] Ask “Someone gave you a pairing code. Where would you enter it? Which press actually adds them?” Stop before submission. Use disposable fixtures for writes.
- [ ] **Finding the task.** Try [contact and pair](../../../crates/interface/cases/design-search.case) and the [Contacts route](../../../crates/interface/verification/design/25-contact-setting.case). Check search order and discoverability. Preserve the library and expert command.
- [ ] **Finding a destination.** Compare a stable page name and labeled switcher with the wrapping header. Preserve Local settings, Organs, Nearby, Add contact, My devices, Mail, Discovery and Public profile. Keep Reconnect near connection state and credits reachable.
- [ ] **Filling or submitting.** Compare paste, QR image and camera. Try revealing camera choice only when scanning. Check whether Scan visibly fills the code and Add known contact clearly commits. Verify Enter, cancellation, focus return and the local name *Luna*.
- [ ] **Resizing.** Repeat the [364 px](../../../crates/interface/verification/design/26-limit-364.case) and [363 px](../../../crates/interface/verification/design/26-limit-363.case) boundary both ways. Check the anchor, Scan, complete labels, keyboard order and draft retention.

<a id="acceptance"></a>

### Signed-in Fiote trial during the pilot

Use a normal workspace, an unrelated item, Organ Castle and a connected conversation. Start without a prepared selection, sketch, notes, library or custom rule. Use disposable data for automation.

1. Type *Luna*. Focus the composer. Have Fiote identify the intended Organ, inspect the route, make two notes and build a grouped alternative with optional camera detail. Visit Nearby and return. Verify the name, camera framing, original and unrelated item.
2. Edit one note and move a candidate piece while Fiote works. Ask for a revision. Verify both edits survive, the group keeps its identity and the notes fit. Check the mapping from control to editable part, clipped bounds, tokens and override scope. Refresh the permitted region and verify the model gets the updated view.
3. Select the unrelated item. Save the intended group by conversation, add a copy and exercise each Scan example. Save again manually with **Save as Custom Castle** or **Ctrl+Shift+S**. Reopen and check members, text, style, geometry, grouping and local targets. No camera opens or contact is added.
4. Try a stale edit, another thread, a workspace switch, revocation and Stop during a pending change. Check the refusal and undo one completed edit while preserving a human correction.

Record revision, results, saved members, permission prompts and interventions. A first access decision and a real design choice are expected. Setup trips, pasted IDs and human repairs each leave that step open. Compare [selection](../../../crates/interface/cases/design-selection.case), [copy isolation](../../../crates/interface/cases/design-isolation.case) and [workspace restart](../../../crates/interface/cases/fiote-workspace-reopen.case).

<a id="handoff"></a>

### From a decision to a native component

- [ ] Save the chosen group with task, dimensions, revision, alternative and counterexample. Map each existing control and shortcut. Specify state owners, token roles, narrow layout, focus order, hit areas, authority and recovery. Label inert examples.
- [ ] Implement in the owning component. Test in a clean workspace without the sketch or thread. Check identities, data, settings, discovery, resize and reopening. Verify a newcomer can finish the task and find other destinations unaided.

<a id="sequence"></a>

## Following sessions

- [ ] **Record Castle and comparisons.** Ask which field or revision will receive the change and what will survive reopening. For Electrothermal feedback, compare the two readings, their units and their input revisions.
- [ ] **Sync, Karma and Transfer.** Observe the [Sync task](#sync), one condition and consequence, and the acting Person, terms and missing signer. Keep proposed effects inert.
- [ ] **[Fiote](#fiote), Edit and simple Sands.** Follow the thread into management, interrupt work and check the subject stays clear. Test pointer reach, camera restoration and the same paragraph idle and editable. Ask which copy responds and what Save includes.

<a id="rules"></a>
<a id="journeys"></a>

## Five tasks to observe across tools

Give only the task. Use disposable fixtures and stop before publishing.

1. **“Someone gave you a pairing code. Add them as Luna.”** Watch the first search, identity, discovery of Scan and a resize midway through entry.
2. **“Put Night shift on the wall, show it in a second view, then remove just the second view.”** Check label versus Record, title collision, Area and presentation undo. Look up the original afterwards.
3. **“I have five on hand, have promised two, and want to be warned when I run low.”** Use two simulated parties and a disabled rule. Vary the order of proposals, agreement and confirmation. Ask which quantity is read and when.
4. **“Make this light stay on longer. Compare it with the old behavior and keep the better one.”** Change A again after preview. Switch to B, return, rerun and ask which value was kept.
5. **“Move this door, undo the move, then prepare a copy that someone else can see.”** Try an impossible offset. Check private notes, the visitor view and future propagation. Record any missing handoff separately.

Record first action, time to locate the subject, wrong turns, hints, predicted and actual effect, misleading success and unaided recovery. Repeat after a break without teaching the route.
