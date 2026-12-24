# One design session with Fiote

[Design system](Design-System.md) · [Work order](../README.md) · [Later sessions](../Design.md#in-lince) · [Workspace capabilities](Review.md#setup) · [Organ pilot](../Design.md#pilot) · [Component index](31-Index.md) · [Fiote follow-ups](../Fiote.md)

Use this guide to compare layouts together. [Final](../Fiote.md) tracks the remaining Fiote checks. The [original Fiote specification](https://github.com/lince-social/lince/blob/2594d1f155ede631708fc8840a3d102e1355eeea/institute/trails/design/Fiote.md) explains the F1–F4 references in the regression cases.

[Connect and talk](#talk) · [Build beside the conversation](#build) · [Use the four examples offline](#examples) · [Run the signed-in trial](#doit)

<a id="talk"></a>

## Connect and talk

**Start on an empty desktop.** Move the pointer to the bottom-left corner to reveal the controls. Choose **Edit mode → Sand store**, type **Fiote** or **chat** in the filter, click **Fiote Castle** and choose **Done editing**. You can type a request immediately. If Automatic needs its first account, **Enter** opens **Connect a provider**. Connecting returns you to the unsent draft. Check **To** and press **Enter** to send it.

**Find a conversation.** Threads are on the left, with the conversation on the right. In a narrow Castle, click the sidebar icon labelled **Threads** to reach both the conversation list and **Settings**. **+** at the top or **Ctrl+N** starts a draft. **Settings** at the bottom holds Providers, Fiotes, Threads, Voice, Permissions and Advanced. **←** returns to the same thread and draft.

**Connect a model.** In **Settings → Providers → Add**, search for your service. For local Ollama, choose **Ollama**, leave the default address if it runs on this computer and click **Connect**. It needs a running server with a model installed. No key is needed. For an OpenAI-compatible service, choose **More ways** and enter its base URL and key if required.

**Use the keyboard.** Type the service name in **Search providers**. Enter opens an exact match or a single result. For a partial name with several results, keep typing or choose one. Check the service name above the key or server field. Enter in that field does the same thing as **Connect**.

**Check the model account.** Open it in **Settings → Providers**. **Check** refreshes the model list without sending a message. **Send a test message** asks for a short greeting and shows the reply. The provider may count that message.

**Connect an agent program.** For an installed agent that speaks the Agent Client Protocol (ACP), choose **More ways → Another agent program**. Use a program you trust. Enter its executable and the full path of the folder you want it to work in. Open **Agent options** only if it needs arguments, environment settings or additional folders. Choose **Save agent**. Your draft stays in the composer.

**Check an agent program.** In **Settings → Providers**, open its account and choose **Check**. This starts the program and asks it to open a session without sending a message. If it needs sign-in, choose one of the methods it offers, finish signing in, then choose **Check** again. You can [change the model](evidence/fiote/agent-model.png) and other settings the program offers here. To try it, return to the thread and send a message. Read each permission request above the composer before deciding.

**Just talk.** In a new thread open **To**, choose **Lince Fiote** or another Fiote with a model account, then switch **Chat only** on. Try “Our project is Orion. What is our project called?” Close and reopen Lince, then ask “Which project?” [See the replies from a local model.](evidence/fiote/ollama-chat.png)

**Choose who answers.** Create a second Fiote in **Settings → Fiotes → Add**. Name it, choose its model, turn it on and save. In **To**, choose one or more speakers. You can search each speaker’s model list by name, model ID or server address. If two providers have the same model, check the address before sending. [See two Fiotes pick up the conversation after a restart.](evidence/fiote/chat-pair.png)

**Check an existing thread.** Open **⋯ → Thread details → Who answers**. A thread can keep its original account after you change that Fiote’s default in Settings. Choose a different model here for this thread or **Use Fiote’s settings again** to follow that Fiote’s defaults. The **Chat only** switch stays as you set it. If the provider refuses a model, use **Choose a model** beside the failed reply. Check the account address in **Providers** if necessary, then return and press **Ask again**.

<a id="build"></a>

## Build beside the conversation

**Build in the same thread.** Open **⋯ → Thread details → Who answers** and turn **Chat only** off. The switch applies to this Fiote's next replies here. It leaves other participants, existing workspace grants and other threads alone. To take away access, use **Workspace access**. With either setting the conversation still goes to your chosen provider.

**Try a component beside the conversation.** Connect a provider with a tool-capable model. Clear the canvas selection, leave **To** on **Automatic** or choose a Fiote, then send this message.

> Build a project card here with an editable note that says Call Nora, and a button labelled Details that shows and hides the text Next review on Friday. Group the pieces together.

Check the name and workspace above the composer and choose **Allow here**. If the card runs off the edge, click **Show on canvas** under the thread title. It can zoom out slightly to [fit the card beside Fiote](evidence/fiote/show-on-canvas.png). When several Fiotes have access, open **Workspace access** and use **Show on canvas** beside the right name. Sharing a view is a separate choice.

Click **Details** twice and edit the note. See [the card](evidence/fiote/ollama-card.png), [the hidden detail](evidence/fiote/ollama-hidden.png) and [the edited note](evidence/fiote/ollama-edited.png) from a local Ollama session.

Under the answer, check how many editable notes, buttons and fixed labels Fiote found on the canvas. Open **Show 2 steps** to see the individual requests. The number varies with the work. If the model had to check your edits again before saving, you can see each attempt there. If a reply stalls, **Stop** ends the reply. Changes that already appeared stay in place.

**Keep it.** Ask “Read my latest edits. Save this as a Custom Castle called Project plan and put a copy beside us.” Edit the copy and try both buttons. Each should affect only its own card. If saving succeeded and copying failed, ask “Add a copy of Project plan using that exact saved name.” You can also open **Custom Castles** and choose **Project plan** after reopening Lince. The saved component works offline.

In [this trial after a restart](evidence/fiote/ollama-copies.png), the card on the right still says **Call Nora on Monday**. Only the copy on the left changed to **Separate plan**.

You can also save a grouped card yourself, even after closing the conversation. In **Edit mode**, select the note and press **Ctrl+Shift+S**. Check the item count in **Save as Custom Castle**, enter a name, press **Enter** and choose **Add copy**. Finish editing. The copy should come into view. Type a different note on the copy and check that the original stays as you left it.

**Try two separate inputs.** Open a new thread on a clear part of the canvas and ask for something different.

> Make a packing list here. Group these three pieces, in this order. First put a fixed title saying Road trip. Under it put two separate editable notes I can type into. The first note should say Passports and the second should say Chargers.

Look for **2 editable notes · 1 fixed label** under the answer. If the model draws boxes you cannot type in, ask it to replace each one with an editable note. Change **Chargers** to **Chargers and adapters**. **Passports** should stay as it was. See [the edited list](evidence/fiote/ollama-packing.png).

Save the three items as **Road trip** and choose **Add copy**. Change **Passports** to **Tickets** on just the copy. After reopening Lince, check [the two independent lists](evidence/fiote/ollama-lists.png). Both should keep **Chargers and adapters**.

**Hide an item and keep the edit.** In a new thread, try “Make me a shopping list right here with Milk and Apples. I want to edit each item and hide it when I buy it.” [See the two items beside the conversation.](evidence/fiote/shopping-beside.png) If your model needs more detail, tell it which parts should work independently.

> Make me a shopping list right here. Give me two editable notes I can type into, Milk and Apples. Under each one add a button that hides and shows just that note. Label the buttons Toggle item 1 and Toggle item 2. Keep all four pieces together.

Look for **2 editable notes · 2 toggle buttons**. Replace Milk with **Oat milk** by hand. In the same conversation, ask “Change Apples to Plums and rename its button Hide fruit. Keep my other edit.” Check that Oat milk stays put and **Hide fruit** acts only on the second note. Hide it with the first button, type **Pears** in the second note and press the first button again. Both edits should still be there.

If an update fails, check the canvas before trying again. Fiote rejects a stale edit as a whole. Ask it to check the list again and change just the second item. If you do want to replace your own edit, say which note and what you want it to say.

**Try two actions in one card.** Start a thread and ask for a travel card.

> Make a travel card beside our conversation. Group these five pieces together. Use one editable note saying Lisbon. Give the button called Flight its own label to show or hide, Gate 12. Give a second button called Hotel a separate label to show or hide, Room 4. Use those exact texts.

Click **Flight**. The gate should disappear and the room should stay. Click **Hotel**. Both details should now be hidden. Restore them, change **Lisbon** to **Madrid** and save the five pieces together as **Travel card**. Reopen Lince and add a copy. Try a different destination and press a different button on each card. [See the original card with the edit preserved.](evidence/fiote/travel-reopened.png)

Fiote can place editable notes, text and Squares, link a Square to show or hide a piece, change their arrangement and save a group. A drawing of a counter or a camera control still needs a real counting or camera action. For a working first example, ask for the note and toggle above.

<a id="examples"></a>

## Use the four examples offline

Download the examples or the desktop bundle from a [matching Fiote run](../../../../.github/workflows/fiote.yml). In a test workspace open **Custom Castles** and use the info button to find its folder. Copy the `.castle` files there, keeping any existing files. Choose **Refresh custom Castles from disk**. The scripted sessions saved these components.

| Choose | File | Try it |
|---|---|---|
| Project plan | `project-plan.castle` | Edit the note and press **Toggle details**. |
| Road trip | `road-trip.castle` | Change either packing item and check the other one. |
| Travel card | `travel-card.castle` | Replace **Madrid** with your destination. **Flight** and **Hotel** show and hide different details. |
| Groceries | `groceries.castle` | Type into either item. Hide it, edit the other and bring the first back. |

The [scripted conversation](../../../../crates/interface/cases/fiote-workspace.case) and [restart](../../../../crates/interface/cases/fiote-workspace-reopen.case) exercise the native controls, provider protocol and local edits. The earlier [manual replay](evidence/workspace/desk.case) left the request unsent. The [signed-in session](#doit) checks the choice and quality of the work by your own model.

<a id="prepare"></a>

## Start with what is on the desk

1. **Point or name.** Select Organ Castle and write “Show me why this is confusing.” Fiote should keep that subject when focus enters chat. For a new component, “Make an editable stock note here with a button to hide and show it” needs no prior selection.
2. **Work side by side.** Fiote finds open space, adds editable notes and builds just the part under discussion. The user can type into a note, drag a piece or change a local style. The next turn starts from what is there now.
3. **Keep a useful version.** Say “Save this group as Contact entry” or select it and choose **Save as Custom Castle**. The same local result should be available through either route. Add a second copy when comparing alternatives. No library needs to be visible.

**Returning to a draft.** Choose **Connect a provider** in the draft or open **Settings → Providers → Add**. Choose **Continue with ChatGPT** or search for a service. For a running Ollama server, choose **Ollama**, enter its base address such as `http://localhost:11434/` without `/v1`, and click **Connect**. No key is needed. For an OpenAI-compatible server, use **More ways → Endpoint** with its API address. If you already sent a message, use **Connect a provider** in that conversation and then **Ask again** on the unanswered message.

**Choose who answers.** Use **Ctrl+N**, leave **To** on **Automatic**, type in **Message** and press **Enter**. For a named helper, open **Settings → Fiotes → Add**, give it a name, choose its model and save it as described below. In a new thread, select one helper or several in **To**. In an existing conversation, **To** offers **Always** and **When mentioned**. See [two helpers answering in a reopened thread](evidence/fiote/ollama-team.png). Start a new thread to use a changed default.

**If a small model needs guidance.** Try these optional **Instructions** based on the [working card](evidence/fiote/ollama-card.png) made with `lfm3:latest` on Ollama.

> Use the native lince_workspace tool for canvas requests. First inspect. After approval, use the returned revision to edit. Use a note for editable words and text for a fixed label. For a toggle, put the button label in the new item's button field. Leave positions to Lince. Before revising, inspect again and send only the pieces and fields that should change. Keep responses short.

**Before the signed-in trial.** In **Settings → Providers**, open the account and choose **Check** to list its models. **Send a test message** makes a separate request. In **Fiotes**, open the participant, choose **Model**, turn it on if needed, and choose **Save changes**. Wait for **Saved** and reopen the Fiote to check the choice. To change a ready Fiote later, go to **Settings → Fiotes → Change model** beside its name, pick a model and choose **Save changes**. In a conversation, **… → Thread details → Who answers** shows what that thread uses. Choose **Use Fiote's settings again** to remove its override. Reopen details before sending the next message.

[Connection choices](../../../../crates/fiote/src/communication/adapters.rs) · [Providers](../../../../crates/fiote-castle/src/session/settings/providers.rs) · [Connection check](../../../../crates/fiote/src/communication/check.rs) · [Native tool registration](../../../../crates/cell/src/fiote.rs)

## A brief to give the native Fiote

These are sample turns. No script, pasted guide or special configuration should be required.

> Look at this Organ Castle with me. See how I try to add a contact. Keep Luna. Try Nearby and come back. Put what went wrong and the relevant design rule in two editable notes beside it.

> Build just the header and code entry in the space on the right. Keep other pages reachable. Let Scan options reveal the camera detail. Leave the actual camera and contact actions unwired.

> Keep my new wording and the label where I put it. Move Scan up. Save the group as Contact entry and put a second copy below it.

> Keep the first version. Write down what the permanent component needs to preserve.

**What Fiote can see.** Controls and geometry are available with access. **Share sketch view** also lets a vision-capable model request the visible sketch, capture-enabled source and attached popups on the primary output. Switching workspaces stops sharing. Ask for a fresh view after edits. Organ navigation covers Organs, Nearby and Add contact. Camera, pairing and sending stay outside this permission.

<a id="access"></a>

### What the conversation may do

Access belongs to this Fiote, thread and workspace until revoked or Lince closes. A request within existing authority should proceed directly. If permission is missing, give the person an understandable choice here, with a short description such as “Inspect Organ Castle and edit the notes and components we create here.” Show any actual sharing of rendered content with the connected model. Keep the current scope, activity, Stop and revoke available without occupying the canvas when idle.

| Request | Expected behavior |
|---|---|
| “Make a new component here” | Create local pieces, group them, edit them and save a new local file within the agreed scope. No blank template, selected source or behavior rule is required. |
| “Change this existing sketch” | Resolve the chosen group. If it falls outside the current grant, offer to include that specific group here. Keep unrelated items and the source untouched. |
| “Go to Nearby and back” | Use verified navigation on the chosen source. Keep the draft. A new destination on that route should never prompt for a new rule. |
| “Wire this button” | A local show or hide link is ordinary sketch work. Expose the actual target and effect before enabling a real Action. Use its existing authorization and review. Never treat a request for a visual sketch as permission to pair, send or run a device. |
| “Stop” or “Undo that move” | Cancel pending work. Show completed changes. Undo only the named agent edit when safe. A human correction made afterwards must survive. |

**Using the native conversation.** Select the source before sending. When matching Castles appear, hover to locate the right one and choose **Allow here** above the composer. A source Castle stays read-only. To resume an existing sketch, select all the Sands of its group. A request in another conversation appears under **Needs you**. Each Fiote needs its own decision.

Once approved, open **Workspace access** under the thread title to **Share sketch view**, **Stop sharing view** or **Revoke access**. You can also revoke from **Settings → Permissions**. **Stop**, beside Send, interrupts pending work and keeps completed edits. With several replies it lists each Fiote and **Stop all**. You can ask Fiote to undo a particular edit in this session. The [native tool](../../../../crates/cell/src/fiote/workspace_tool.rs) gets the conversation identity directly from Lince.

### Give Fiote a view of the actual result

Ask which note can be read in the [overlapping arrangement](evidence/workspace/overlap.png), then move it to the [separated position](evidence/workspace/notes.png). Both values exist in both states. Fiote must distinguish the frames, identify what obscures the note and check the result again after moving it.

For a visual task, use a fresh, bounded view of the chosen surface, with its visible clipping and relevant overlays. Bind it to the current page, camera, scale and revision. Mask unrelated and protected content before sharing. If the model cannot receive images, label any findings based only on control data. A manual [Park region capture](../../../../crates/interface/src/desktop.rs) via [Attach files or Paste image](../../../../crates/boards/src/threads/composer.rs) can help diagnose the problem. It cannot count as automatic feedback.

<a id="doit"></a>

## Verify a normal conversation from start to finish

For the [remaining Fiote checks](../Fiote.md#remaining), first verify your chosen model after restarting. For an installed agent, check the saved folder and model and send one harmless message. For a model provider, [build a card](#build), edit a note, request a second change, save and reopen a copy. Check each button on both cards.

**Voice is separate.** In **Settings → Voice** choose your input and output. **Check microphone (3 seconds)** reports the level and discards the sample. With the English voice installed, **Test speaker** plays a fixed phrase. **Stop test** or leaving the page ends the test. For a one-time grant, use **Settings → Permissions → Allow one voice action**. **Cancel voice permission** withdraws that grant and stops the action it started.

During the Organ pilot, try the [workspace scenario](../Design.md#acceptance) with the shipped tool registry. Start with no prepared notes, candidate, library, custom behavior or Laboratory window. Use invented values. Keep an unrelated placement near the work.

| Check | Pass condition |
|---|---|
| Resolve intent | Click the source, then the composer. The request still identifies that placed Castle even if canvas selection changed. Ambiguous matches can be highlighted. A new unrelated selection during execution never redirects a write. |
| Create from scratch | With nothing selected, ask for a small counter, a label and an inert control. Fiote places them in clear space on the requested workspace, saves the group and returns its identity. No stock changes. |
| Navigate | Add contact → Nearby → Add contact leaves *Luna* and the camera framing intact. No reconnect, pairing or camera access. Record both the activated control and resulting page. |
| Collaborate | Fiote creates two notes. Edit the second before its next write. Move one piece. Fiote preserves both changes, adjusts the other piece and verifies actual fit. Retrying an operation creates no extra placement. |
| Save and reuse | Change the human selection to the unrelated item. Save the known candidate through chat. Reopen the file and verify its members, content, editable text, style, positions, grouping and local targets. Repeat via the selection command. The unrelated item stays out. |
| Interrupt | Stop during a pending write. Revoke access and attempt another harmless change. Test a second thread, a workspace switch and a stale control. Check all mutation paths and confirm the original, unrelated placements and other workspace remain unchanged. |

Record any request for manual setup, repeated permission, person-supplied capture or physical rescue. Each one identifies the operation that still needs work. Keep the original, observed failure, applicable rule, accepted sketch, unresolved states and [implementation note](../Design.md#handoff) together in the workspace.

<a id="contract"></a>

## What the tools can actually do

**For developers.** These are implementation details and limits of the current tools. Use the existing paths behind the conversation. Names, internal IDs, permission checks and operation receipts belong in the implementation and diagnostics.

### Where to check regressions

| Capability | Implementation | Behavior to protect |
|---|---|---|
| [Delivery](Review.md#isolation) | [Event scopes](../../../../crates/content/src/reactive.rs), [Square dispatch](../../../../crates/sands/src/sand.rs) and the [Area test](../../../../crates/interface/cases/design-isolation.case) | Check the exact recipient IDs, including a hidden detail. Move a target after registration. One press should reach each permitted target once and none across an isolating edge. Reopen with an intentional broadcast. |
| [Save](Review.md#save) | [Stage selection](../../../../crates/stage/src/shell/select.rs), [Castle round trips](../../../../crates/interface/src/castles.rs) and [library guards](../../../../crates/interface/src/geist/coverage_tests/library_tests.rs) | Use the [selection case](../../../../crates/interface/cases/design-selection.case). Require a saved pair and the same membership on Add. Change one included child during naming. A stale preview must preserve the name and write nothing. |
| [Conversation](Review.md#fiote) | [Scripted Fiote turns](../../../../crates/cell/tests/geist/fiote_turn.rs), [control coverage](../../../../crates/interface/src/geist/coverage_tests/controls_tests.rs) and [Canvas tests](../../../../crates/engine/tests/canvas.rs) | Run a whole request through the native registry. Verify target retention across composer focus, authorization, creation, one save after a retry and interruption before a late write. Repeat from another thread. Follow with the signed-in run above. |

Keep the historical replays as evidence of the original behavior. Add separate positive cases for the changed build to the [native suite](../../../../crates/interface/cases/). Preserve the first mandatory [Protein filter check](../../../../crates/interface/cases/protein-filter.case) and the [narrow Edit check](../../../../crates/interface/cases/edit-panel-narrow.case). A test suite running in Laboratory is independent of how a person starts a Fiote conversation.

### Inspect and operate named controls through Geist

Use [the native tools](../../../../crates/transport/src/native/catalog/tools.rs) in the conversation. `lince_geist` takes a `request` **string**. These are the inner requests, with the UID taken from the previous answer. Finish paging before opening another large response. Treat the currently attached desktop's description as authoritative.

| Question | Inner request or check |
|---|---|
| What does this desktop expose? | `{"do":"describe","owner":"desktop"}` |
| Which item did the user pick? | `{"do":"discover","owner":"desktop","query":{"selected":true}}` |
| Which controls are present now? | `{"do":"discover","owner":"desktop","query":{"subject":"UID","mount":true}}` for a permitted placement. Check kind, title, mounted state, named controls, available members, value, focus and selection. |
| What part of the component is that? | `{"do":"read","call":{"owner":"desktop","member":"component","version":1,"subject":"UID"}}` returns the matching live paths, names, roles and sizes it can expose. |
| Would this press require review? | Use `offer` with `write` true on the proposed call. For an advertised `activate`, provide owner `desktop`, version 1, subject UID and the **exact part array**. An offer checks the operation. It does not press the button. |

1. Refer to the [live control catalogue](../../../../crates/interface/src/geist/control.rs). Use only advertised members. For a note, check its current value, then use the field's `insert` or `replace` with text through the delegated behavior. Read it again. A note is a Sand. Editing an underlying Record through a document tool would be a different operation.
2. Reuse the [behavior editor's](../../../../crates/interface/src/geist/panel.rs) validation and the [Cell's delegation checks](../../../../crates/cell/src/geist.rs). Today a draft must be saved and enabled before invocation. Let the host resolve the allowed operations and any necessary binding from the in-thread decision. Check the actual caller and current grant on execution. Fiote cannot enable its own revision or approve its own review. Cover the mutation paths available through other native tools as well. A binding alone does not restrict unrelated Canvas calls.
3. Invoke the granted binding with a distinct ticket for each intended operation. Retain that ticket for retries. The operator handles **Approve** or **Decline** where required. Read decision history and rediscover the resulting state. A page switch can replace every row. A `live/` suffix identifies a temporary instance. A disabled, private, ambiguous, replaced or manually controlled target is a reason to stop that action.
4. Check an operator's interruption before the next step. A guard can catch a changed field during review. It cannot protect a decision made from an old note before the guard was taken. Compare the current value with the exact base of the proposed edit. Prefer a separate suggestion to overwriting concurrent work.
5. Treat a normal press as potentially consequential. The [Organ page loop](../../../../crates/sync/src/organ.rs) uses the same button helper as Reconnect. Check its actual review response. Only mark proven side-effect-free navigation as such. An agent calling a handler can succeed even when a popup intercepts a person's pointer.

[Item discovery](../../../../crates/interface/src/geist/workspace.rs) · [Request types](../../../../crates/nucleus/src/geist.rs) · [Desktop routing](../../../../crates/interface/src/geist.rs) · [Component read and edit](../../../../crates/interface/src/geist/document.rs)

### Place and edit the candidate through Canvas

- Use `lince_describe` for `inspect-canvases` and `canvas`, then `lince_action` with the returned schemas. Select an explicit connected local target. Read `Registry` and `Inspect`, then page through `InspectElement` where available. Save placement, active workspace, size, position, parent and revision for each permitted piece. Respect [protected placements](../../../../crates/interface/src/canvas_host/snapshot.rs) and missing parts. Do not extract secrets or coordinate-click through a refusal.
- A granted desktop `workspace/add-item` can request a Store kind at the view center. Read back its actual placement and check that its bounds leave the source visible. Use `Move`, `Resize` and `Group` for layout. Test in a crowded workspace, with a second user edit between creation and placement. Do not identify the new member by list position. A selection group moves together. A layout parent owns reflow.
- Use [targeted edits](../../../../crates/nucleus/src/canvas/authoring.rs) on supported parts. Retain prior overrides when replacing a `SetPart` value. Do not issue a blanket reset. Use a unique request ID for each intended mutation and the current expected revision. After a timeout, look up the receipt for that ID. After a stale revision, inspect again and preserve any manual work. Compare the readback with the visible result. `Applied` and `Saved` are different outcomes. Use the matching receipt for supported undo, never a blind global undo.
- For an optional behavior, name the input, target, event, consequence and recovery in the note first. A Protein can supply an authorized reading. A change goes through the relevant ordinary Action with its actual schema and permissions. For supported parts, `SetLink` routes an event and `SetBehavior` associates a part and event with an Action. Keep them disabled until a safe fixture needs them. [Native decoration](../../../../crates/interface/src/canvas_host/native_parts.rs) can run the old click handler **and** the new one. Use a fresh passive part and verify one press produces one intended effect. Never test that on a real commit button.

[Canvas requests and receipts](../../../../crates/nucleus/src/canvas.rs) · [Dispatch and origin](../../../../crates/engine/src/canvas.rs) · [Inspector targeting](../../../../crates/interface/src/canvas_host/inspector.rs) · [Undo history](../../../../crates/interface/src/canvas_host/history.rs)

<a id="practice"></a>

### Test a local interaction and a deliberate broadcast

1. Create an editable **Scan options** trigger and a **Camera number** detail. Pick that detail as the local target. Save and add a copy without changing either caption or target. Click the second trigger. Exactly one detail should remain, in the first copy. Reverse the roles, then move, rename and reopen the pieces.
2. Explicitly switch to a broadcast with two matching recipients. Verify the preview and a two-to-zero change in one press. Put one pair inside an Area and select Isolation. Each trigger should now affect one detail. Move the Area, disable Isolation and repeat. An old, unmodified file must retain its documented behavior.
3. Run the same operations by hand and through Fiote. Verify the identities of the affected details as well as the count. Neither case should run a camera or a commit operation.

**Original replay.** [The named toggle](evidence/workspace/behavior.case) has an empty *Event sent on click* field. The *Shows or hides Squares named* setting alone broadcasts. [Changing both endpoints](evidence/workspace/isolated.png) made one pair independent. [The isolation replay](evidence/workspace/isolation.case) shows the old behavior in both directions. Keep these observations distinct from the [new requirements](Review.md#isolation).

**Where the editor slows the work.** In the [test fixture](evidence/workspace/behavior.case), Square name started at y 2173 and Shows or hides Squares named at y 2288 in the scrolling Item controls content. The operator needs the event, target, scope and text together. Try showing these first for an interactive Square or a text Sand, and remember the inspector section when moving to the other end of a link. Keep lighting and material controls reachable for spatial work.

### Connect the live control to its editable part

**The two views overlap only partly.** Geist can tie a live control to a component name and size. Some inspector commands then require a unique name. Canvas native inspection can name several rows “Button” and report no text. Its measured boxes and local values for fill, border, gap, padding, radius, text and font size do not establish the fully resolved theme or final pixels. A Canvas placement alias and a desktop UID are different addresses. Never join solely by label, array order or guessed ID prefix.

[Geist control inspection](../../../../crates/interface/src/geist/control.rs) reports the live part, generation, bounds, clipped bounds and style. The `canvas_part` field is present when a native part can be identified. Resolve against the current placement and generation before editing. For a stale or protected row, stop and inspect again. The [signed-in trial](../Design.md#acceptance) checks whether the model can verify the actual result. [Drive](../../../../crates/interface/src/driver/run.rs) can reproduce a failure separately in an isolated fixture.

### Save the right thing

**Two ways to save.** For a [manual save](Review.md#save), check the selected members and the capture preview. For a [conversation](Review.md#fiote), identify the intended group and verify the workspace, permission, revision and actual members. Change the selection to an unrelated item during the trial. The saved sketch must still have the requested pieces and leave the other item untouched. Compare both copies after reopening. Portable export is a separate choice.

| Route | What survives and what to verify |
|---|---|
| [Local Custom Castle](../../../../crates/interface/src/castles.rs) · preferred for mixed sketches | Saves a selection and related saved items to a local file. Groups and linked Areas can widen the capture. Program windows are omitted. New placement, group and Area IDs on Add still permit references to shared data. Review what is included before saving. |
| [Geist library operations](../../../../crates/interface/src/geist/features.rs) · same library | Read `castle`. Pass the exact ordered `items` from the reviewed selection and a name to `castle/save`. Any selection change invalidates that proposal. Wait for busy to clear, read status and verify the new file and member count. Offer and review `castle/add` using its returned file. Reinspect the added placements. |
| [Organ composition](../../../../crates/interface/src/canvas_host/compose.rs) · selected subset | `lince.custom_component` converts both text Sands to text, uses default part settings and produces an empty event list here. Square falls outside this conversion. A [component Button](../../../../crates/nucleus/src/component.rs) requires a real Action. Never fabricate an action just to draw a button. |
| [Canvas export](../../../../crates/engine/src/custom_component.rs) · one placement | `lince.canvas_component` is a separate format. Exporting a placement does not certify an arbitrary group for reuse. Check [factory capabilities](../../../../crates/interface/src/canvas_host/factories.rs) and [validation](../../../../crates/nucleus/src/canvas/validation/component.rs). An agent-origin Add can wrap a native item in a composition for attribution. A native descriptor with `composable` false can then fail nested validation. Verify the exact kind. Preserve attribution and protections if this path needs extending. |

### Reproduce the evidence separately

From Bash at the repository root, the following runs the nine cases against the installed package in disposable state. It creates only test outputs in a temporary directory. Keep this separate from the design conversation. The unpinned case expects a refusal and the overlap case shows two unreadable notes. The behavior case first reproduces a broadcast and then verifies the isolated pair. The isolation case records the date control and both directions across an Area. A full pass includes these counterexamples. Add positive tests against the changed build during the [signed-in trial](../Design.md#acceptance).

    scratch=$(mktemp -d)
    unset LINCE_DATA_DIR LINCE_INTERFACE_DATA DISPLAY WAYLAND_DISPLAY
    mkdir -m 700 "$scratch"/{home,config,data,state,cache,run}
    HOME="$scratch/home" XDG_CONFIG_HOME="$scratch/config" \
      XDG_DATA_HOME="$scratch/data" XDG_STATE_HOME="$scratch/state" \
      XDG_CACHE_HOME="$scratch/cache" XDG_RUNTIME_DIR="$scratch/run" \
      LINCE_CONTENT="$PWD/institute/trails" \
      lince drive --host headless --pictures "$scratch/frames" \
      --report "$scratch/report.json" institute/trails/final/design/evidence/workspace/*.case
