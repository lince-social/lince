# Geist in a running Cell

## Start with a selection

Open **Laboratory → Geist → Rules and models** or open the behavior section of the selected item's properties. In the behavior editor choose **Owners**, select an owner in **Discovered features** and use **Browse**. Open a placement to see its current parts. Select a reading or an action and check the operation before adding it. A new draft starts with the current selection when one is available.

The **Operation** field accepts a native call. An operation identifies an owner, a member, a version, an optional subject and part path, and its arguments. Use a placement UID for a presentation and a Record UID for data. Bind a repeated control by a semantic key where available. A path containing `live/` expires when that incarnation goes away. A missing client remains unavailable until its owner attaches. Never use a translated label as a saved identifier.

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

Without `--stream`, one JSON request reads to EOF. With `--stream`, each line is one request or response. Use `--serve` for ongoing supervised work, including Karma effects, scheduled observations and recovery of persistent training. A one-shot invocation does not run a second scheduler. The authenticated Facade receives the same JSON at `POST /geist` under the session's origin and principal. Fiote uses the `lince_geist` tool with a `request` argument. Mobile's Geist panel talks to the same Engine. The client or Cell supplies the principal.

To save the example replace `preview` with `install` and omit `event`. Copy the **entire** returned `binding` object, including its revision, in place of the sample below. Use a fresh ticket for a new decision. Retrying the same ticket and event returns its existing receipt.

```json
{"do":"change","binding":{"uid":"REPLACE","revision":1},"change":"enable"}
{"do":"invoke","binding":{"uid":"REPLACE","revision":1},"ticket":"sample-1","event":{"x":7}}
{"do":"history","binding":{"uid":"REPLACE","revision":1},"after":0}
{"do":"replay","binding":{"uid":"REPLACE","revision":1},"ticket":"sample-1"}
{"do":"change","binding":{"uid":"REPLACE","revision":1},"change":"release"}
```

Replay evaluates recorded observations and outputs offline. If an acknowledgement is lost, inspect the actual owner and use `reconcile` with evidence. Several independent owners cannot commit as a single transaction. An uncertain dispatch is never silently sent twice.

## Make the binding respond to a backend event

Choose an existing Rule or Program. Its stable UID and the binding's UID identify different objects. Give the draft the source UID in its `karma` list. In Laboratory, open **Karma activation**, enter **Karma Program UID** and choose **Allow Program in draft**. On mobile, sign in and choose **Geist → Karma → Allow source in draft**. Save the draft, enable it and keep the new binding UID and revision.

For a Rule, put the pinned binding in the consequence. For example, a Rule watching `@inventory` with condition `>=2` can offer a decision for the existing `@plan` Record. Replace `BINDING_UID` and the revision below with the enabled pair.

```text
@plan: geist({"uid":"BINDING_UID","revision":1,"operation":"decide","budget_ms":30000,"review":true})
```

On mobile **Set draft consequence** fills this field on the open Rule. Save the Rule. The decision receives the Rule's input at `/event/inputs/result/value`. Review a proposed change using the resulting ticket. A Signal additionally pins its numeric producer, lifetime and minimum confidence. The [joined Rule and Signal case](tests/geist_karma.rs) includes both the producer definition and a second Rule consuming the result.

For an active Program, supply its Act template slug and destination Record instead. Choose a Program with a Manual trigger to use **Connect**, then **Trigger**, or send the following requests through the same local stream. Replace the example identifiers with the current ones. Keep the responsible Cell running for scheduled work.

```json
{"do":"connect","program":"PROGRAM_UID","template":"ACT_TEMPLATE","target":"RECORD_UID","binding":{"uid":"BINDING_UID","revision":1,"operation":"decide","budget_ms":5000,"review":true}}
{"do":"trigger","program":"PROGRAM_UID","ticket":"manual-1"}
{"do":"connect","program":"PROGRAM_UID","template":"ACT_TEMPLATE","target":"RECORD_UID","binding":null}
```

The last request disconnects the route. Release the binding separately to stop other activations. Replacing the binding creates a new revision that requires a new grant and connection.

## Connect another feature or policy

- Ask for `{"do":"describe","owner":"native"}` to list declaration families. Add a `member` with a family name to see the source fields. Use `offer` with a concrete call and `write:true` to resolve its review requirement. Native engine calls use the action name as the member. Protein calls use the query source.
- Use the `geist` owner to observe another saved binding, invoke a pinned, enabled revision or propose an inert draft. For an invocation set `args.binding` and `args.event`. The host supplies the child ticket. Calls share a deadline and have depth and fan-out limits. A behavior cannot approve its own work, reassign a provider or enlarge its grant.
- For a plugin or client implement `engine::geist::Owner` and retain the lease from `engine.behaviors.attach`. Resolve the authenticated actor on every request. Return the versioned catalogue on Describe and authorized instances on Discover. Read obtains observations, Check validates without writing and returns a guard and review flag. Apply rechecks the guard, deadline and authority at the native owner. Release drops holds and subscriptions. See [a separate owner with stale and uncertain deliveries](tests/geist.rs) and [the desktop mailbox](../interface/src/geist.rs).
- For automatic observations, add `"wake":{"changes":["reading_name"],"period_ms":250,"limit":100}` to the draft. An empty changes list runs on every tick. Use the physics clock for high-rate controls. For a Rule, add its Program UID to the draft's `karma` list. Set the Rule consequence to the pinned binding or use `connect` with its program, template, target and binding. Use `decide` with an optional typed Signal to feed another Rule. See [the two-Rule journey](tests/geist_karma.rs). Add a thread or agent UID explicitly to `fiotes` for Fiote execution.
- Record authorized examples using **Watch and record**, then **Train and compare**. Select channels and units, add episodes, prepare the project, choose the method and create the job. Estimate, enqueue, start and inspect it. Use **Verify and use job artifact** to obtain the artifact ID. Map the model's input expressions and output names in the behavior editor, preview and enable the new revision. The [headless journey](../laboratory/tests/geist_product.py) includes the complete request sequence.
- Use [the numeric service example](../laboratory/examples/geist_service.py) for a teacher or external trainer. Attach an operator-owned provider with `{"do":"provider","name":"local","socket":"/absolute/private/model.sock"}`. Sending a null socket withdraws it. For a signed-in client the local operator uses `provider-for` with a `person` UID. Provision a separate worker directory and private socket per person for training. Withdraw it under the same UID. A structured provider uses a big-endian u32 length and UTF-8 JSON on a private connection. Echo version 1 and the nonce, returning only the declared outputs. The [structured peer case](tests/geist.rs) shows the exchange. Clients without the local worker can attach a protected Linux worker socket as provider `laboratory`. Run `lince geist --directory "$experiment" --worker-socket "$experiment/lab.sock"` on that host.
- Other registered Laboratory methods use member `study` with `method`, `input` and `parameters` in the native encoding. Use UTF-8 or byte arrays. The input and output digests belong to the study receipt. Read `output` with the digest as subject and optional `offset` and `limit`. Reduced enforcement requires explicit local trust.
- **Scenario experiments** prepares editable examples and training observations. **Design alternatives** works on independent site branches. **Editable scene** can fork a saved Workspace scene. Preview a candidate against the current head, review the owner changes, then keep or undo. Check the fidelity and units of each study before interpreting its result.

## Verification

The integration workflow publishes a revision-specific bundle of linked executables and their libraries. From the repository root, after extracting it under `target/`, run the following once on a fresh copy. On a host with the matching system loader omit `--relocate`.

```sh
python3 -I -B crates/laboratory/tests/geist_product.py target/geist-suite \
  --revision "$(git rev-parse codex/geist-integration)" --relocate --full \
  --output target/geist-evidence
```

Each stage receives its own temporary HOME and XDG directories. Inspect the per-stage logs and report. Use `--plan-stage 02` in place of `--full` to exercise just stage 02's reference examples. The inventory distinguishes a matching declaration, a missing route and a disconnected deployment. Registry counts describe registrations only. They cannot certify successful execution, physical fidelity or target hardware timings. See the [verification record](GEIST-ACCEPTANCE.md) for completed points.
