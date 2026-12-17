# One design session with Fiote

[Design plan](Design.md#plan) · [Organ pilot](Design.md#pilot) · [Critique vocabulary](Design.md#alpha) · [Component index](31-Index.md) · [Native evidence](Design.md#proof)

[See the combined native test](evidence/workspace/desk.png) · [Open its replay](evidence/workspace/desk.case)

**Goal for the first sitting.** You should be able to say “keep the name I typed, put Scan alongside the code, keep the other pages reachable” and watch the *same group* change beside the real Add contact page. Both of you can edit the notes and the group. Agreement yields a small specification for the future native component. It takes no source edits to move a piece.

## Prepare the room once

1. Use an isolated local workspace with invented contact details. Keep the source on the left, two Editable text Sands beside it and clear space for a small candidate. Leave the user's actual material outside the exercise. Stay on the current local desktop throughout. A test run in a separate process cannot control this desk.
2. Open Organ Castle by searching **pair** in the Store. Enter *Luna* as a local name on Add contact. Leave the code empty. Keep the cursor out of secrets. Put “Evidence” in one note and “Rule and decision” in the other. For the header, place two independent text Sands. For the save test, use an unwired Square and a text Sand. A saved local Castle can supply these starting pieces next time.
3. Place **Custom Castles**. In Edit select that item, use **Pin to screen / Unpin from screen** on its toolbar and leave Edit. Keep the library out of the comparison area. [Why pinning matters](Design.md#proof).
4. In Fiote's **AI connections**, use the native **ChatGPT subscription · native Fiote** connection and **Continue with ChatGPT** if a connection is needed. Choose the connected profile and an available model that can call tools. Use an ordinary Fiote thread. A dedicated Laboratory turn has a different tool registry. Behavior management can stay open separately. A repository directory, external coding harness and code-writing permissions are unnecessary for this session.
5. Have Fiote report the real target and the names and values of the two notes. Verify both on screen. Verify native tools in the conversation itself. If the tools are absent, check the session type, connection and attached local interface before changing any component code.

[Connection choices](../../../crates/fiote/src/communication/adapters.rs) · [Sign-in controls](../../../crates/fiote-castle/src/session/connections.rs) · [Connection check](../../../crates/fiote/src/communication/check.rs) · [Native tool registration](../../../crates/cell/src/fiote.rs)

**Make the guide available inside Lince.** Paste the brief below in the working conversation, or attach this Markdown file from the design directory using a text-capable connection. The [Assistant request panel](../../../crates/fiote-castle/src/session/assistant.rs) recognizes Markdown and PNG files. Verify the recipient before sharing. The design notes themselves stay in Editable text Sands. This companion file is not automatically imported as a Lingua Record.

## A brief to give the native Fiote

> We are revising one decision in this workspace. Inspect the selected Organ Castle. Locate the two notes by their contents and the candidate pieces by their current identities. Tell me what you can actually see and which parts you can only describe from controls. If the target is ambiguous, stop there.
>
> First watch how I try to add a contact. Then trace Add contact → Nearby → Add contact using only the allowed destinations. Tell me what changed, what remained and which control would commit. Keep Luna. Do not pair, reconnect, access a camera, send, share, run an automation or change the source's layout or theme.
>
> Put observations in Evidence and a rule number, interpretation and one testable proposal in Rule and decision. Read my changes before writing again. Keep my corrections. If I move something, work from that position.
>
> With my agreement, change only the candidate. Show just the header and code-entry decision. Keep the other destinations accounted for. Use inert parts first. Describe the intended effect of each stand-in in the note. Pause for my reaction on this canvas. Keep a recoverable version of an accepted arrangement. Leave a short implementation note describing what a native version must preserve.

<a id="access"></a>

### Find the conversation grant without giving it away

In the installed desktop, open **Laboratory → Geist → Rules and models**. Scroll the lower section to **Fiote access**, open it and scroll again. [The first view](evidence/workspace/rules.png) also offers *Test real Fiote conversation*. That sends a greeting in a special thread with model tools disabled. Leave it alone. Keep the actual conversation open in Fiote.

In the [access replay](evidence/workspace/access.case), expanding the section already near the bottom left [the controls below the fold](evidence/workspace/access-open.png). Both the UID field and the grant button had zero visible instances. After scrolling I [found both controls](evidence/workspace/access-visible.png) and focused the empty UID field. I did not grant a behavior. The [current checkout](../../../crates/workspace/src/item/controls.rs) also offers **Item controls → Behavior** when the behavior host is present. That tab was absent in the installed Edit capture.

Ask Fiote for the current conversation UID. The [native session](../../../crates/fiote/src/prompt.rs) supplies separate identifiers for the Fiote Record and the thread. Use the thread identifier for this session. A Fiote-wide grant also covers other conversations. Verify the permitted actions in the behavior draft and follow the [delegation steps](#contract). A design improvement here would offer the active conversation by name, display its scope and show how to revoke it. A user should not have to transcribe an internal ID and scroll between the permission and the save action.

### Give Fiote a view of the actual result

For the pilot, use Park's [Capture a region](../../../crates/interface/src/desktop.rs) where available. Frame the selected surface and any edge or popup that matters. Check the crop yourself before sharing. In the intended conversation use [Message tools](../../../crates/boards/src/threads/composer.rs) → [Attach files or Paste image](../../../crates/boards/src/threads/tools.rs). The [native ChatGPT adapter](../../../crates/fiote/src/communication/chatgpt.rs) accepts image input for compatible models. These are source-supported steps. No image was sent to a provider in this audit.

Try the [overlap frame](evidence/workspace/overlap.png) and [separated frame](evidence/workspace/notes.png) in an approved test thread. Ask which note can be read independently and what obstructs the other. A shared still can go stale. Include the placement, page, camera, scale and note revision. After a layout change, take a new crop. If this works, the missing convenience is a fresh, permission-bound view of the chosen surface without repeated file handling. If it fails, check image support and the actual outgoing content before attributing the failure to the model.

## Run the smallest end-to-end check

| Step | What Fiote and the operator do | Pass or stop |
|---|---|---|
| Find | Fiote lists connected canvases, identifies the active workspace and reads the selected subject. Compare its title, kind, placement, state and neighbors against what the operator sees. | One authoritative target. If the two Organ names collide, identify the one that exposes Nearby. Do not guess by list order. |
| Bound | The operator delegates only the agreed behavior to this conversation. Fiote reads both notes. Name the permitted placements and the fields that must remain untouched. | Show the scope and how to pause it. Geist delegation alone does not restrict every other local tool. Use fixtures. |
| Navigate | Visit Nearby, rediscover controls, return to Add contact and read the field again. If the operator prefers to click, Fiote observes the before and after states and labels this a guided transition. | The correct page changes, Luna survives and no commit occurs. Count prompts and manual rescues. If each page requires a new rule, record that cost. |
| Edit | Add the first finding to the second note. The user changes it before Fiote's next write. Have Fiote re-read and preserve the correction. | First note and source unchanged. A stale update must stop or rebase with the user. Never silently replace someone else's paragraph. |
| Compose | Move one candidate piece. The user moves it again. Ask Fiote to align the other piece with the new position. Compare intended and visible bounds. | The original instance and the user's move survive. Each note is readable. A second invocation of the same request produces no extra placement. |
| Save | Select only the candidate. Preview included members. Save as a local Custom Castle. Bring back another copy in clear space, change its text and compare both copies. Reopen on the test workspace. | Verify content, local appearance, group motion and event state separately. A queue acknowledgement proves none of those. Record restart as untested until actually reopened. |
| Stop | Pause the behavior and try the harmless visit again. Also check a different thread without the grant. Record what happened to a pending operation when Stop was pressed. | The delegated invocation is refused outside its grant. Inspect already applied changes before reverting. Stop does not undo them. |

If the tool connection or a grant is missing, continue the critique on the same canvas. The operator can perform that step and Fiote can document the limitation. Keep a list of the exact handoffs. Each repeated handoff is a candidate for a small product fix.


<a id="contract"></a>

## What the tools can actually do

This section is for the person implementing or operating the agent. The design conversation should use ordinary names. Keep tool IDs in working notes, out of the proposed interface.

### Inspect and operate named controls through Geist

Use [the native tools](../../../crates/transport/src/native/catalog/tools.rs) in the conversation. `lince_geist` takes a `request` **string**. These are the inner requests, with the UID taken from the previous answer. Finish paging before opening another large response. Treat the currently attached desktop's description as authoritative.

| Question | Inner request or check |
|---|---|
| What does this desktop expose? | `{"do":"describe","owner":"desktop"}` |
| Which item did the user pick? | `{"do":"discover","owner":"desktop","query":{"selected":true}}` |
| Which controls are present now? | `{"do":"discover","owner":"desktop","query":{"subject":"UID","mount":true}}` for a permitted placement. Check kind, title, mounted state, named controls, available members, value, focus and selection. |
| What part of the component is that? | `{"do":"read","call":{"owner":"desktop","member":"component","version":1,"subject":"UID"}}` returns the matching live paths, names, roles and sizes it can expose. |
| Would this press require review? | Use `offer` with `write` true on the proposed call. For an advertised `activate`, provide owner `desktop`, version 1, subject UID and the **exact part array**. An offer checks the operation. It does not press the button. |

1. Refer to the [live control catalogue](../../../crates/interface/src/geist/control.rs). Use only advertised members. For a note, check its current value, then use the field's `insert` or `replace` with text through the delegated behavior. Read it again. A note is a Sand. Editing an underlying Record through a document tool would be a different operation.
2. In the [behavior editor](../../../crates/interface/src/geist/panel.rs), inspect the draft and exact calls. Under **Fiote access** use **Fiote or conversation UID** → the specific conversation → **Allow in draft**. Validate, **Save new** and **Enable** the reviewed revision. For an existing grant, use the version’s revision controls and verify the active binding. The installed build offers **Replace saved**. The reviewed checkout shows **Compare revisions** in that position. A proposed draft alone gives no permission to execute. The [Cell checks the delegation](../../../crates/cell/src/geist.rs). Fiote cannot enable a revision or approve its own review.
3. Invoke the granted binding with a distinct ticket for each intended operation. Retain that ticket for retries. The operator handles **Approve** or **Decline** where required. Read decision history and rediscover the resulting state. A page switch can replace every row. A `live/` suffix identifies a temporary instance. A disabled, private, ambiguous, replaced or manually controlled target is a reason to stop that action.
4. Check an operator's interruption before the next step. A guard can catch a changed field during review. It cannot protect a decision made from an old note before the guard was taken. Compare the current value with the exact base of the proposed edit. Prefer a separate suggestion to overwriting concurrent work.
5. Treat a normal press as potentially consequential. The [Organ page loop](../../../crates/sync/src/organ.rs) uses the same button helper as Reconnect. Check its actual review response. Only mark proven side-effect-free navigation as such. An agent calling a handler can succeed even when a popup intercepts a person's pointer.

[Item discovery](../../../crates/interface/src/geist/workspace.rs) · [Request types](../../../crates/nucleus/src/geist.rs) · [Desktop routing](../../../crates/interface/src/geist.rs) · [Component read and edit](../../../crates/interface/src/geist/document.rs)

### Place and edit the candidate through Canvas

- Use `lince_describe` for `inspect-canvases` and `canvas`, then `lince_action` with the returned schemas. Select an explicit connected local target. Read `Registry` and `Inspect`, then page through `InspectElement` where available. Save placement, active workspace, size, position, parent and revision for each permitted piece. Respect [protected placements](../../../crates/interface/src/canvas_host/snapshot.rs) and missing parts. Do not extract secrets or coordinate-click through a refusal.
- Begin with the user's placed pieces. A granted desktop `workspace/add-item` can request a Store kind at the view center. Let the camera settle, identify the new placement, then move it to free space. Check its visible bounds before adding the next. Use `Move`, `Resize` and `Group` for the layout. For the equivalent manual trial, resize in Edit, Ctrl + right-drag around the candidate, check the selection count, choose **Group** and drag one part in Edit. A selection group moves together. A layout parent is what should own reflow.
- Use [targeted edits](../../../crates/nucleus/src/canvas/authoring.rs) on supported parts. Retain prior overrides when replacing a `SetPart` value. Do not issue a blanket reset. Use a unique request ID for each intended mutation and the current expected revision. After a timeout, look up the receipt for that ID. After a stale revision, inspect again and preserve any manual work. Compare the readback with the visible result. `Applied` and `Saved` are different outcomes. Use the matching receipt for supported undo, never a blind global undo.
- For an optional behavior, name the input, target, event, consequence and recovery in the note first. A Protein can supply an authorized reading. A change goes through the relevant ordinary Action with its actual schema and permissions. For supported parts, `SetLink` routes an event and `SetBehavior` associates a part and event with an Action. Keep them disabled until a safe fixture needs them. [Native decoration](../../../crates/interface/src/canvas_host/native_parts.rs) can run the old click handler **and** the new one. Use a fresh passive part and verify one press produces one intended effect. Never test that on a real commit button.

[Canvas requests and receipts](../../../crates/nucleus/src/canvas.rs) · [Dispatch and origin](../../../crates/engine/src/canvas.rs) · [Inspector targeting](../../../crates/interface/src/canvas_host/inspector.rs) · [Undo history](../../../crates/interface/src/canvas_host/history.rs)

### Try one reversible interaction without writing code

The [recorded experiment](Design.md#local) works with two Editable text Sands. Use harmless invented names in a scratch session. The visible words and the event target are different properties.

1. Write **Scan options** on one Sand and **Camera number** on the other. These stand for a disclosure and its detail. Do not attach a device or a real submit operation.
2. In Edit select the detail. Scroll the right Item controls down to **Sand settings**. Enter `audit-camera-016` in **Square name**. Select the trigger and return to the same section. The second selection can put you back at the top of a long inspector.
3. Give the trigger **Square name** `Scan options`. In **Shows or hides Squares named**, enter `audit-camera-016`. Leave **Event sent on click** empty. The target setting alone makes this a real button. Outside Edit click the body away from the text caret. Check that only the intended detail disappears and returns.
4. After Save and Add, keep both details visible. Before using the copy, change the copied target's **Square name** and its trigger's **Shows or hides Squares named** together to a fresh name such as `audit-camera-017`. Check the original while operating the copy. [Before](evidence/workspace/after.png) and [after](evidence/workspace/isolated.png) show why the extra step matters.

**Where the editor slows the work.** In the [test fixture](evidence/workspace/behavior.case), Square name started at y 2173 and Shows or hides Squares named at y 2288 in the scrolling Item controls content. The operator needs the event, target, scope and text together. Try showing these first for an interactive Square or a text Sand, and remember the inspector section when moving to the other end of a link. Keep lighting and material controls reachable for spatial work.

### Know when to ask for engineering work

**The two views overlap only partly.** Geist can tie a live control to a component name and size. Some inspector commands then require a unique name. Canvas native inspection can name several rows “Button” and report no text. Its measured boxes and local values for fill, border, gap, padding, radius, text and font size do not establish the fully resolved theme or final pixels. A Canvas placement alias and a desktop UID are different addresses. Never join solely by label, array order or guessed ID prefix.

**Small proposed connection.** Where both inspectors already have the same mounted row, return its Canvas placement and part path alongside the Geist path, plus the current generation. Reuse `native_parts::part_id`. Carry allowed token source, override scope and clipped bounds when known. Reject a stale or protected row. For a truly visual review, let the operator share just the chosen rendered area at the current scale, omitting protected content and unrelated windows. Verify that the selected connection can consume the frame. Otherwise have a human judge the pixels. [Drive](../../../crates/interface/src/driver/run.rs) can independently reproduce a failure in isolation. It does not show what is currently on the user's desktop.

### Save the right thing

| Route | What survives and what to verify |
|---|---|
| [Local Custom Castle](../../../crates/interface/src/castles.rs) · preferred for mixed sketches | Saves a selection and related saved items to a local file. Groups and linked Areas can widen the capture. Program windows are omitted. New placement, group and Area IDs on Add still permit references to shared data. Review what is included before saving. |
| [Geist library operations](../../../crates/interface/src/geist/features.rs) · same library | Read `castle`. Pass the exact ordered `items` from the reviewed selection and a name to `castle/save`. Any selection change invalidates that proposal. Wait for busy to clear, read status and verify the new file and member count. Offer and review `castle/add` using its returned file. Reinspect the added placements. |
| [Organ composition](../../../crates/interface/src/canvas_host/compose.rs) · selected subset | `lince.custom_component` converts both text Sands to text, uses default part settings and produces an empty event list here. Square falls outside this conversion. A [component Button](../../../crates/nucleus/src/component.rs) requires a real Action. Never fabricate an action just to draw a button. |
| [Canvas export](../../../crates/engine/src/custom_component.rs) · one placement | `lince.canvas_component` is a separate format. Exporting a placement does not certify an arbitrary group for reuse. Check [factory capabilities](../../../crates/interface/src/canvas_host/factories.rs) and [validation](../../../crates/nucleus/src/canvas/validation/component.rs). An agent-origin Add can wrap a native item in a composition for attribution. A native descriptor with `composable` false can then fail nested validation. Verify the exact kind. Preserve attribution and protections if this path needs extending. |

### Reproduce the evidence separately

From Bash at the repository root, the following runs the eight cases against the installed package in disposable state. It creates only test outputs in a temporary directory. Keep this separate from the design conversation. The unpinned case expects a refusal and the overlap case shows two unreadable notes. The behavior case first reproduces a broadcast and then verifies the isolated pair. A full pass includes these counterexamples.

    scratch=$(mktemp -d)
    unset LINCE_DATA_DIR LINCE_INTERFACE_DATA
    mkdir -m 700 "$scratch"/{home,config,data,state,cache,run}
    HOME="$scratch/home" XDG_CONFIG_HOME="$scratch/config" \
      XDG_DATA_HOME="$scratch/data" XDG_STATE_HOME="$scratch/state" \
      XDG_CACHE_HOME="$scratch/cache" XDG_RUNTIME_DIR="$scratch/run" \
      LINCE_CONTENT="$PWD/institute/trails" \
      lince drive --host headless --pictures "$scratch/frames" \
      --report "$scratch/report.json" institute/trails/design/evidence/workspace/*.case

**Leave this record of the session in the workspace.** Name the original, relevant rule, failed prediction, accepted change and rejected alternative. Keep the original route, placement IDs for this session, local Castle name, which controls were inert, any actual behaviors and their paused state, known data references, missing checks and the [handoff to implementation](Design.md#handoff). The durable specification should still make sense after those temporary IDs disappear.

