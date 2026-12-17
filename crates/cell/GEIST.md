# Geist in a running Cell

## Start with a selection

Open **Laboratory → Geist → Rules and models** or open the behavior section of the selected item's properties. In the behavior editor choose **Owners**, select an owner in **Discovered features** and use **Browse**. Open a placement to see its current parts. Select a reading or an action and check the operation before adding it. A new draft starts with the current selection when one is available.

The **Operation** field accepts a native call. An operation identifies an owner, a member, a version, an optional subject and part path, and its arguments. Use a placement UID for a presentation and a Record UID for data. Bind a repeated control by a semantic key where available. A path containing `live/` expires when that incarnation goes away. A missing client remains unavailable until its owner attaches. Never use a translated label as a saved identifier.

Keep the destination fixed when saving an Engine action. For a quantity, choose the Record UID once and vary `/amount`. In a grouped update, bind only the amounts under the selected Record UIDs. A direct command can still follow a current slug, but reassigning that slug must never redirect a saved grant. Canvas mutations need an explicit Canvas UID and the intended placement. A model can supply its new position or displacement. If the placement disappears, choose a new one and review the binding again.

Choose a rule, an artifact or a provider. Map expressions from `/reads`, `/event`, `/memory` or `/model`. Only a declared slot can replace a value inside an action's arguments. A slot combines a JSON pointer, a value expression and a bounded domain. Supply a condition on the action to omit it. An empty action list can still return a decision or record a demonstration.

Protein returns a Record's quantity as decimal text. Use `{"to-real":{"read":"/reads/current/0/quantity"}}` when a numerical model needs the value. For an exact change, keep the original reading and use `sum-exact` or `difference-exact`. The expression `{"exact-text":{"sum-exact":[{"read":"/reads/current/0/quantity"},{"literal":"0.125"}]}}` adds one eighth and formats the result for `set-quantity-exact`. Restrict `/amount` with a `decimal-text` domain whose bounds carry `scale` and `value`. Use `equal-exact` to compare values across scales. The [Record journey](../laboratory/tests/geist_product.py) uses a trained model to choose a correction and checks the Record before and after approval.

**Validate** resolves authority and reads. **Preview** can disclose the selected inputs to a configured provider. It never applies the proposed actions. **Save new** creates an inert revision. **Enable** binds that revision to current grants. **Run** returns the decision or a pending proposal. Approve the exact proposal or decline it. **Pause** keeps memory. **Release** ends influence and resets controller state. It does not undo prior effects. Restore or undo at the owning feature.

## Use the same host without a view

Use a separate directory for an experiment. The following commands assume a prebuilt `lince` on PATH. The shell variable remains set for later commands.

```sh
experiment=$(mktemp -d)
lince geist --directory "$experiment" --stream <<'JSON'
{"do":"describe"}
{"do":"describe","owner":"engine","member":"set-quantity-exact"}
{"do":"describe","owner":"laboratory"}
{"do":"coverage"}
{"do":"preview","draft":{"name":"Double","budget_ms":5000,"runtime":"rule","reads":{},"result":{"add":[{"read":"/event/x"},{"read":"/event/x"}]}},"event":{"x":7}}
JSON
```

Without `--stream`, one JSON request reads to EOF. With `--stream`, each line is one request or response. Use `--serve` for ongoing supervised work, including Karma effects, scheduled observations and recovery of persistent training. A one-shot invocation does not run a second scheduler. The authenticated Facade receives the same JSON at `POST /geist` under the session's origin and principal. Fiote uses the `lince_geist` tool with a `request` argument. The client or Cell supplies the principal.

To save the example replace `preview` with `install` and omit `event`. Copy the **entire** returned `binding` object, including its revision, in place of the sample below. Use a fresh ticket for a new decision. Retrying the same ticket and event returns its existing receipt.

```json
{"do":"change","binding":{"uid":"REPLACE","revision":1},"change":"enable"}
{"do":"invoke","binding":{"uid":"REPLACE","revision":1},"ticket":"sample-1","event":{"x":7}}
{"do":"history","binding":{"uid":"REPLACE","revision":1},"after":0}
{"do":"replay","binding":{"uid":"REPLACE","revision":1},"ticket":"sample-1"}
{"do":"change","binding":{"uid":"REPLACE","revision":1},"change":"release"}
```

Replay evaluates retained observations and outputs offline. When a graph uses `retain: false`, replay returns the redacted receipt and `No input retention`. The recomputed result and match verdict are both null. No external calls are made. If an acknowledgement is lost, inspect the actual owner and use `reconcile` with evidence. Several independent owners cannot commit as a single transaction. An uncertain dispatch is never silently sent twice.

A private native event evaluated locally with one Engine action records its ticket and a fingerprint of the intended action before dispatch. Cell checks that the source and deadline are still valid after the write. If the process stops after dispatch and before recording the result, the `history` request shows the unresolved attempt. Check the affected object before confirming whether the effect happened. Recovery can read older two-file receipts. Keep clients on the same version while a binding is active.

## Make the binding respond to a backend event

Choose an existing Rule or Program. Its stable UID and the binding's UID identify different objects. Give the draft the source UID in its `karma` list. In Laboratory, open **Karma activation**, enter **Karma Program UID** and choose **Allow Program in draft**. Save the draft, enable it and keep the new binding UID and revision.

For a Rule, put the pinned binding in the consequence. For example, a Rule watching `@inventory` with condition `>=2` can offer a decision for the existing `@plan` Record. Replace `BINDING_UID` and the revision below with the enabled pair.

```text
@plan: geist({"uid":"BINDING_UID","revision":1,"operation":"decide","budget_ms":30000,"review":true})
```

Save the Rule. The decision receives the Rule's input at `/event/inputs/result/value`. Review a proposed change using the resulting ticket. A Signal additionally pins its numeric producer, lifetime and minimum confidence. The [joined Rule and Signal case](tests/geist_karma.rs) includes both the producer definition and a second Rule consuming the result.

For an active Program, supply its Act template slug and destination Record instead. Choose a Program with a Manual trigger to use **Connect**, then **Trigger**, or send the following requests through the same local stream. Replace the example identifiers with the current ones. Keep the responsible Cell running for scheduled work.

```json
{"do":"connect","program":"PROGRAM_UID","template":"ACT_TEMPLATE","target":"RECORD_UID","binding":{"uid":"BINDING_UID","revision":1,"operation":"decide","budget_ms":5000,"review":true}}
{"do":"trigger","program":"PROGRAM_UID","ticket":"manual-1"}
{"do":"connect","program":"PROGRAM_UID","template":"ACT_TEMPLATE","target":"RECORD_UID","binding":null}
```

The last request disconnects the route. Release the binding separately to stop other activations. Replacing the binding creates a new revision that requires a new grant and connection.

In **Watch and record**, choose **Wait for Karma Start** for a finite schedule that should stay dormant after Enable. Set `"wake":{"period_ms":1000,"limit":10,"on_start":true}` and allow both source Rules in the draft's `karma` list. Use the same binding revision in their consequences, with `"operation":"start"` on arrival and `"operation":"stop"` on departure. A supervisor must be running. An approved Start pins the source Rule and the Cell checks it again before every scheduled decision. A manual invocation has its own ticket. Stopping a schedule leaves earlier owner changes intact.

## Connect another feature or policy

- Ask for `{"do":"describe","owner":"native"}` to list declaration families. Add a `member` with a family name to see the source fields. Use `offer` with a concrete call and `write:true` to resolve its review requirement. Native engine calls use the action name as the member. Protein calls use the query source.
- Use the `geist` owner to observe another saved binding, invoke a pinned, enabled revision or propose an inert draft. For an invocation set `args.binding` and `args.event`. The host supplies the child ticket. Calls share a deadline and have depth and fan-out limits. A behavior cannot approve its own work, reassign a provider or enlarge its grant.
- For a plugin or client implement `engine::geist::Owner` and retain the lease from `engine.behaviors.attach`. Resolve the authenticated actor on every request. Return the versioned catalogue on Describe and authorized instances on Discover. Read obtains observations, Check validates without writing and returns a guard and review flag. Apply rechecks the guard, deadline and authority at the native owner. Release drops holds and subscriptions. See [a separate owner with stale and uncertain deliveries](tests/geist.rs) and [the desktop mailbox](../interface/src/geist.rs).
- For automatic observations, add `"wake":{"changes":["reading_name"],"period_ms":250,"limit":100}` to the draft. An empty changes list runs on every tick. Use the physics clock for high-rate controls. For a Rule, add its Program UID to the draft's `karma` list. Set the Rule consequence to the pinned binding or use `connect` with its program, template, target and binding. Use `decide` with an optional typed Signal to feed another Rule. See [the two-Rule journey](tests/geist_karma.rs). Add a thread or agent UID explicitly to `fiotes` for Fiote execution.
- Record authorized examples using **Watch and record**, then **Train and compare**. Select channels and units, add episodes, prepare the project, choose the method and create the job. Estimate, enqueue, start and inspect it. Use **Verify and use job artifact** to obtain the artifact ID. Map the model's input expressions and output names in the behavior editor, preview and enable the new revision. The [headless journey](../laboratory/tests/geist_product.py) includes the complete request sequence.
- Use [the numeric service example](../laboratory/examples/geist_service.py) for a teacher or external trainer. Attach an operator-owned provider with `{"do":"provider","name":"local","socket":"/absolute/private/model.sock"}`. Sending a null socket withdraws it. For a signed-in client the local operator uses `provider-for` with a `person` UID. Provision a separate worker directory and private socket per person for training. Withdraw it under the same UID. A structured provider uses a big-endian u32 length and UTF-8 JSON on a private connection. Echo version 1 and the nonce, returning only the declared outputs. The [structured peer case](tests/geist.rs) shows the exchange. Clients without the local worker can attach a protected Linux worker socket as provider `laboratory`. Run `lince geist --directory "$experiment" --worker-socket "$experiment/lab.sock"` on that host.
- Other registered Laboratory methods use member `study` with `method`, `input` and `parameters` in the native encoding. Use UTF-8 or byte arrays. The input and output digests belong to the study receipt. Read `output` with the digest as subject and optional `offset` and `limit`. Reduced enforcement requires explicit local trust.
- **Scenario experiments** prepares editable examples and training observations. **Design alternatives** works on independent site branches. **Editable scene** can fork a saved Workspace scene. Preview a candidate against the current head, review the owner changes, then keep or undo. Check the fidelity and units of each study before interpreting its result.

## Inspect coverage and find a deployment

**All operations → Coverage** lists declaration counts and the active deployments. Choose **List families**, enter a family such as `engineering-edits`, then use **Inspect family** and **Next operations**. For the same source details on the stream send the following requests.

```json
{"do":"coverage"}
{"do":"discover","owner":"native","query":{"family":"engineering-edits","limit":16}}
{"do":"read","call":{"owner":"laboratory","member":"library","version":1,"args":{"limit":16,"detail":true}}}
```

Pass the whole returned `next_query` to the next discovery. Its inventory digest prevents paging across different source inventories. For the library, pass `next` as `args.after` and keep the original filters. Entries for the same weights can have distinct mappings. **Find models for these channels** compares input and output order, units, bounds, conversions and cadence. Review a transfer when the subject or revision changes. A matching interface establishes no permission or behavioral quality. Unprofiled weights still need a verified mapping. Local provider labels describe saved attachments. Reconnect a replaced Unix socket and review affected grants. A matching socket identity alone cannot establish a working service.

For a new owner, **Operations** supplies the templates. **Browse** supplies subjects. A returned call can specify its own version, subject, part path and arguments. Choose a member before a separate subject ID. **Mount and browse** asks the desktop to expose a placement's current controls. An anonymous control uses a live identity to prevent two controls with identical labels from exchanging grants. Rebind it after removal.

### Controls reserved for you

In Physical Workspace, select the device and grant capture yourself. Starting an adapter, copying its private credentials, opening an output and sending a question or frame to Fiote also require direct input. A rule with an older control path cannot reuse it to do any of these things. You can still review actions such as **Disable capture**, **Disconnect**, **Blank surfaces** and **Stop adapters**.

## Replay a saved experiment

Use **Reopen result** and **Replay result** in Laboratory to run the saved inputs in a new worker. The evidence digest identifies the observations recorded when you kept the result. For an older stone bridge, the worker also runs the newer stone-removal trials. These count against the current step budget. Only the trials present in the saved format enter the comparison, and the original evidence stays intact.

## Teach from decisions

1. Use **History** on the chosen revision. In **Train and compare** set the feature schema, period and recorded input and target expressions. A demonstration frame includes `/reads`, `/model`, `/event/event`, `/event/requested`, `/event/effects`, `/event/result` and `/event/status`.
2. Choose **Add history page** for accepted decisions in one episode. To correct one row, set the ticket, enter the complete numeric target vector and choose **Add recorded decision**. A rejected or declined decision requires a correction. A cross-entropy label can include a Boolean mask over classes. Assign every episode to one cohort or leave the split automatic.
3. **Prepare project** preserves private source references, corrections and notes separately from weights. An edited form requires fresh preparation. For a scenario use **Collect examples → Prepare collected training**, then **Create from collected examples**. For the normal form choose **Create job**.
4. For an outside trainer, connect the provider, enter its name, use **Inspect trainer** and **Choose inspected trainer**, and review what it will receive. Estimate, enqueue, start and inspect the job. Compare only jobs with compatible tasks. Export the selected artifact, return to the behavior and check its output routing before enabling it.

A client using a separate Linux worker needs bridge version 2 on both ends and a private worker directory for each principal. Keep the original client state to resume a channel. The client resolves local demonstrations and sends the selected numerical rows, masks and episode assignments. It revalidates authority between training blocks. An interrupted exchange is reconciled with the worker cursor. Look for a paused job before resuming.

### Read a forecast

A hover trial keeps its target fixed. A hinge trial keeps both target and wind fixed. The simulator declares these channels when it records a trial. At each predicted step the model copies them from the current inputs. It never reads a future observation. In the portable model, `retained_inputs` lists the matching input and output positions starting at zero. The same mapping applies to evaluation, planning and the exported candidate. A change to either fixed value requires a new scenario. Imported recordings without this declaration keep their original behavior.

When opening a verified numerical model, Lince reserves memory for the model and both execution lanes. A request can be refused while active decisions hold the available memory. Existing decisions keep their reservations. Retry after they finish or release an unused controller.

## Review a private engineering change

**Engineering studies** offers a blank board, die layout, fastener, body, beam and loaded reach. Use a saved board as `source`, copy its `revision`, and supply `edits`, selected pins, net IDs, limits and an optional stackup. **Use revised board** loads an inspected small result into the next private request. It leaves the original untouched. **Add study action** allows the same worker operation in a rule. Keep its method and enforcement fixed. Map a dimension such as `/input/json/length_m` to a bounded model output.

```json
{"do":"model","task":{"study":{"method":"laboratory.geist.engineering/1","input":{"json":{"operation":"beam","grain_rad":0,"load_n":100,"length_m":1,"width_m":0.05,"depth_m":0.1}},"parameters":"","inline_json":true}}}
```

The worker returns hashes, resource usage and enforcement. Inline JSON is limited to 256 KiB. Page larger native results through `output`. The board solver reports two-layer checks and trace and via forms. Die extraction compares a DC sheet model with a supplied reference. Neither qualifies a manufacturing process.

## Move one object from a button, a Rule or a model

Start with a chair on a bench. In **Behavior connections → Object motion**, choose the bench from **Discovered features** and fill in **Occurrence on the bench**. This identifies the particular chair in that assembly. The motion runs as a private trial.

| Action | What to enter | What to expect |
| --- | --- | --- |
| **Move object** | World coordinates in metres, rotation about up in degrees and a duration in seconds | A straight move to the chosen point, ending at rest. |
| **Triangle with one full turn** | Start at `(0, 0, 1)` m | The chair visits `(2, 0, 1)`, `(0, 2, 1)` and the start. Each leg takes four seconds and turns 120°. |
| **Add momentum** | Upward impulse from 0 to 12 N·s and **Floor Z in the bench world frame (m)** | A 12 kg body starts at rest under gravity. If its origin is 1 m above the bench world origin when resting, enter 1 for the floor. |

Choose **Add motion to this behavior**. Then select what should trigger it.

- For a Square, choose **Activated** and **Use this Square**. For a button, choose the mounted control, **Pressed** and **Use chosen control**. To vary a jump, select a mounted slider and use **Use the selected slider for impulse** after adding the jump.
- For a Rule, pin the saved revision in [Karma activation](#make-the-binding-respond-to-a-backend-event). A repeating trigger can run the same fixed motion with no provider. A Condition can use an authorized numeric observation, including a score derived from audio. Use **Offer an operand to Karma** for the selected reading. Missing, stale or malformed data cannot supply a number.
- For a model, choose its artifact or provider. Use **From, convert and send** to map a named response field to the last action’s argument. Keep the permitted units and range. A score or transcript alone grants no authority to move the chair.

Use **Inspect connections**, **Validate** and **Preview** before saving and enabling. To drive a constrained carriage, attach its motor first. In **Position along rail and drive target**, choose the local axis and **Read position and travel limits**. The example arms below 0.30 m and triggers at or above 0.80 m. The request goes to the drive. A blocked or replaced rail cannot turn that request into a placement edit.

## Change a moving scene or an entire site

In Bench, supply **Motion settings JSON** for the current selection. This example targets role zero. The program provides a field gain and authorizes the timed change through its Boolean channel.

```json
{"fields":{"draft":{"listed":[0],"force_n":[1,0,0],"driven":true}},"redesigns":[{"at_ns":1500000,"selection":0,"driven":true,"mass_kg":2,"inertia_kg_m2":2}]}
```

Inspect `field.draft.gain`, `role0.field.draft.active`, `role0.force.resultant.x`, `redesign.0.apply` and `redesign.0.exchange` in the resolved schema. Use `solid_density_kg_m3` by selection index for mass from a solid's evaluated volume. Inertia remains explicit. The timed scene path admits one prepared change per role at fixed topology and joint frames. Coupled trials use declared collision boxes and refuse expansion into another enabled box. The link-insertion experiment uses its dedicated state transfer.

Under **Design alternatives**, start a private branch from a selected scene or surveyed site. Register sources and resolve masks, inspect terrain, reweigh parts, reserve stock and follow a lot through its transfers. Preview alternatives and compare rules or an exported model on that site. **Keep** records the branch choice. To publish, use **Editable scene → Use site trial** with that branch, review the owner diff, then keep or undo. Fields for structured data accept up to 1 MiB each. Use the typed API for larger supported payloads.

## Verification

Dispatch **Geist integration** from `main` with **acceptance** enabled. Record the run ID and commit. The regular job uses the source audit, a temporary key and the pinned DE440s ephemeris. It collects authenticated owner receipts in `target/geist-actions`. Keep the suite, optimized bundle, logs and comparison reports from the same revision. To run a group of [contract tests](../laboratory/tests/geist_contracts.rs) with an assembled suite, set `revision` to its full commit hash and run

```sh
python3 -I -B crates/laboratory/tests/geist_product.py target/geist-suite \
  --revision "$revision" --contract 02 --output target/geist-contract-02
```

For reference hardware, use the optimized bundle from the **acceptance** run. Follow the [download and timing instructions](GEIST-ACCEPTANCE.md#repeat-the-checks) and verify the revision and hashes before use. Reserve the PC for one performance measurement at a time. The [Design checklist](../../institute/trails/design/Design.md#park) tracks the deferred Park measurements. The private preview and the offscreen GPU checks work in Niri.

Each run uses temporary HOME and XDG directories. Inspect the logs and report. Replace `02` with a group number or use `16` to run all 27 cases. This local invocation cannot certify the complete owner inventory. The inventory distinguishes a matching declaration, a missing route and a disconnected deployment. Registry counts describe registrations only. They cannot certify successful execution, physical fidelity or target hardware timings. See the [verification record](GEIST-ACCEPTANCE.md) for completed points.
