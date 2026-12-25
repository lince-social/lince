# Design

[Final](README.md) · [Interface record in Lince.lingua](../Lince.lingua#r_99NWECF19VKV94HQQ3G3ASMC4M) · [Fiote](#fiote) · [Display checks on hold](Park.md#park)

## Work that can start independently

Keep established actions, shortcuts, permissions and saved state. Resolve a reproducible defect before asking anyone to compare compositions. The **Interface** record in [Lince.lingua](../Lince.lingua#r_99NWECF19VKV94HQQ3G3ASMC4M) defines the design primitives. Use its **Laboratory** examples and **Adoption** checks for each batch.

<a id="sync"></a>

### Sync Castle · live review

Start in the [sync list](../../../crates/sync/src/castle.rs). Find a project, identify the Records and destination, then tell whether the next edit will propagate. Use **+** to compare personal and named folders with the installed plugin choices. Use the menu for general settings, activity and one-time work.

- [ ] In the desktop build, inspect a real conflict, copy its path and open Activity. Return to a selected source, then check the folder picker and keyboard navigation at the normal 520 × 540 size and a narrow width.
- [ ] Observe whether the status, pause action, removal warning and history controls are clear without guidance. Record only concrete problems after comparing with the [headless checks](../../../crates/sync/src/castle/tests.rs).

<a id="fiote"></a>

## Fiote

[Workflow](../../../.github/workflows/fiote.yml) · [Replay cases](../../../crates/interface/verification/fiote/)

<a id="remaining"></a>

### Live checks

- [ ] With two signed-in accounts, check the default and a thread override. After a model retires, [switch accounts](../../../crates/interface/cases/fiote-cross-account.case) and verify that **Ask again** sends the original question once.
- [ ] Use an Ollama model that issues workspace tool calls for [placement and Undo](../../../crates/interface/verification/fiote/live-placement.case.in), [list edits](../../../crates/interface/verification/fiote/live-list.case.in), [restart](../../../crates/interface/verification/fiote/live-list-reopen.case) and [independent copies](../../../crates/interface/verification/fiote/live-copy.case). Qwen2.5 Coder 0.5B returned text for both requests.
- [ ] With a signed-in ACP agent and a live model, edit a disposable file and Record, resume the session and run the [two project checks](../../../crates/cell-services/src/fiote/tests/live_voice/coding.rs). Include a first turn that starts with a tool call.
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

The [overview](../../../crates/sync/src/organ/overview.rs) lists this Cell, contacts and saved addresses. **Register Organ** saves an address. **Add contact** pairs a known contact. **My devices** creates or joins an identity. Open a row for that Organ’s settings. Use **Pages** for the other destinations.

Run the [overview and pairing case](../../../crates/interface/verification/design/organ-overview.case) with disposable data. Check whether people can predict which Organ will change, what each action commits and how to return to their draft.

- [ ] Ask “Someone gave you a pairing code. Where would you enter it? Which press actually adds them?” Stop before submission. Use disposable fixtures for writes.
- [ ] **Finding the task.** Try [contact and pair](../../../crates/interface/cases/design-search.case) and the [Contacts route](../../../crates/interface/verification/design/25-contact-setting.case). Check search order and discoverability. Preserve the library and expert command.
- [ ] **Finding a destination.** Check the page title, the three shortcuts and the Pages menu. Preserve Local settings, Organs, Nearby, Add contact, My devices, Mail, Discovery and Public profile. Keep Reconnect near connection state and credits reachable.
- [ ] **Filling or submitting.** Compare paste, QR image and camera. Open camera options and cancel without scanning. Check whether Scan visibly fills the code and Add known contact clearly commits. Verify Enter, cancellation, focus return and the local name *Luna*.
- [ ] **Resizing.** Repeat the [364 px](../../../crates/interface/verification/design/26-limit-364.case) and [363 px](../../../crates/interface/verification/design/26-limit-363.case) boundary both ways. Check the anchor, Scan, complete labels, keyboard order and draft retention.

<a id="acceptance"></a>

### Signed-in Fiote trial during the pilot

Use a normal workspace, an unrelated item, Organ Castle and a connected conversation. Start without a prepared selection, sketch, notes, library or custom rule. Compare with the [scripted Organ trial](../../../crates/interface/cases/fiote-organ.case) and [restart](../../../crates/interface/cases/fiote-organ-reopen.case). Use disposable data for automation.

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
