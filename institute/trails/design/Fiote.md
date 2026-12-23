# Stage 0 · Finish testing Fiote

<a id="stage-0"></a>

## Resume here · 23 December 2026

The [Wayland checks](#wayland-checks) now use the installed or downloaded desktop executable with a fresh Cell. The [latest results](#wayland-results) cover the clipboard, browser handoff and both recipient menus. For the next review, match the two Fiote runs and the release to the commit containing the menu height fix. Repeat the window test and verify that the last row in **New thread → To** is fully visible. Live ChatGPT authorization still needs the account holder.

**Acceptance goal.** I can configure a provider, choose a model, talk to an agent in a thread, ask Fiote to build an editable component beside me, change it myself and ask for another change without losing mine. The thread should tell me what actually happened. The component and its controls must survive reopening. Codex and native Fiote should each be able to set up the same test cycle through Lince.

Collect each run once and keep the artifacts from one revision together. The two Fiote dispatches deliberately skip each other’s jobs. Check release publication separately. If main advances before publication, use the run artifact. Follow the [testing instructions](../../../AGENTS.md) and the [personal workflow](#personal-workflow).

[Prior observations and limits](#round-evidence) · [Test commands](#run) · [Remaining F4 checks](#remaining) · [Calls](#call-checks) · [Where to debug](#code) · [How to report](#results)

### Verify the seven changes together

Use the [live list](evidence/fiote/live-list.case.in) and [reopen](evidence/fiote/live-list-reopen.case) as the common scenario. Start with Milk and Apples, each with a button. Type **Oat milk** by hand. Then ask for **Pears** and **Buy pears**, keeping the other edit and both buttons. The scripted [shopping walk](../../../crates/interface/cases/fiote-shopping.case) deliberately uses **Plums** and **Hide fruit** before the person edits it again. Check the desktop fields, links, expanded steps and final reply independently. A completed driver or a model’s success claim alone proves little.

| Check | Reproduction and pass condition |
|---|---|
| Hand edits | Include an extra change from Oat milk back to Milk with `from_text` set to Oat milk. The whole unsolicited edit must fail without losing the hand edit. Try with the full tool menu too. Explicitly request “Change Oat milk to Cashew milk” as the positive control. |
| Codex MCP | [Pair a new client](#pairing-check) with unmodified exported TOML and verify a real write, readback and restart. Repeat the connection with JSON. |
| Saved sketch | Compare a follow-up directly after creation, after saving as Pantry and after another inspection of the same revision. A simple rename should offer only the workspace and receipt tools and inspect afresh. Discard stale or ambiguous references. |
| Complete edit | Try note first, button first and both in one call. Stop after the complete verified result. If only one changed, name what remains. Reject Bananas, the other button, an extra item or a changed placement. Toggle each item after reopening. |
| Honest confirmation | Have the provider claim completion without a tool, after inspection alone and after submitting an old revision. Expect no confirmed change. Inspect a partial result and verify no private note is copied into the summary. |
| Phrasing | Compare “Send only the changed words” with “Use only the changed words”, “entry” with “control”, and the Portuguese and Spanish examples in [the tests](../../../crates/fiote/src/runtime/wording.rs). A genuine request to send the result to someone or modify a file must keep other tools available. |
| Retry limit | Repeat failed tool requests with fresh IDs. Expect bounded retries, earlier successful work retained and a single stop explanation in the thread. |

The [literal request parser](../../../crates/fiote/src/runtime/wording/request.rs) covers specific substitutions. Try ambiguous duplicate labels, punctuation, quoted names, a compound label such as “Milk and honey”, a changed canvas during a reply and unfamiliar phrasing. Record any unsafe write or misleading answer. The checks above cover the failures that motivated this patch. They do not establish general language understanding.

- [ ] Record live model, time to the actual edit, time to final reply, evidence of the two button targets and result after restart. Verify there are no more writes after the two correct changes.
- [ ] Recheck explicit Stop and Cell shutdown separately, MCP keyboard paths, pinned thread restart, incomplete reports and numeric results from failed, pending or superseded attempts.
- [ ] Check all three runs and update [the evidence log](#results) for this exact SHA. Keep incomplete or blocked checks open.

### Previous round and shared features

- [x] Reviewed the [Fiote suite](../../../.github/test-fiote.sh) in the [completed run](https://github.com/lince-social/lince/actions/runs/51199057572). The Cell, Castle, interface, coverage, compile and example jobs passed. The new tests include selected Record writes, Karma authorization, pairing, call routing, audio transport and simulated Realtime replies. A main push alone does not dispatch that workflow.
- [ ] Repeat the [ten existing checks](#remaining) for account setup, providers, threads, components and speech. Include a non-OpenAI provider, a real agent program, switching models, restarting the Cell and reopening a component offline.
- [ ] In a disposable Unix Cell, pair Codex through **Fiote → Settings → MCP**. Try a second client with JSON. Verify the advertised permissions and private configuration, restart the Cell, edit access, reject stale revisions, disconnect, reconnect and revoke a live client. Check that activity excludes prompts, tool arguments, results and tokens.
- [ ] Have both native Fiote and the paired client set up a harmless Command with a Frequency and Karma Rule. Verify a real local completion, cancellation, failure and retry against the same status Records. Check Protein quantities `0`, `1` and `-1`, receipt reuse and preservation of prior evidence. Repeat with restricted grants and prove that a saved rule cannot bypass them. Follow the [personal workflow](#personal-workflow) for installation-specific work.

<a id="call-checks"></a>

### Fiotes in calls

Use two devices with this build and a scratch Cell on each. Install the local recognizer and spoken voice needed under **Fiote → Settings → Voice**. Start a thread call and open **Call Fiotes**. Permissions last for this call and cover later invitations. The name and announced inputs and outputs are visible to other participants. Model choices, wake phrases and a separate call role are saved locally per Fiote.

- [ ] Invite and remove guests. Withhold permission on one device, allow on both, add a late joiner, withdraw during a reply, use Stop everything, leave and rejoin. Verify that processing pauses, playback stops and temporary context clears. Confirm ordinary mute, video, sharing and Leave still work independently.
- [ ] Test the default local transcription path with a configured provider. Try Phonon-2 and both Moonshine sizes. Compare name addressing, a custom alias such as “banana split”, an alias followed by a pause, a wrong speaker and an expired request. Try the shared recorded sound separately. Check the ten-second request window and optional twenty-second follow-ups. Open discussion sends every eligible turn for a decision. Verify silence on a pass.
- [ ] Try chat input with spoken output, speech with chat replies, both outputs and silent notes. Verify no replay of old messages, agent posts, shared program audio or generated speech. Check interruptions, overlapping speakers, a muted host, long speech and a slow model. Check request-only, recent (three minutes) and call context. Each retained buffer is bounded to 64 KiB. Save a transcript deliberately and confirm leaving does not save one.
- [ ] In **Model → Multimodal**, set a full Chat Completions URL supporting WAV `input_audio` or a Realtime WebSocket URL supporting 24 kHz PCM. Choose the model served there. Use HTTP or WS on loopback, HTTPS or WSS elsewhere. Supply only the name of an optional `LINCE_CALL_…` key variable. Try a local model and a cloud endpoint. Check missing credentials, unsupported inputs, timeouts and cancellation. Audio goes in utterances. Realtime opens a socket per activated turn and can return voice. HTTP returns text for local speech synthesis.
- [ ] Verify camera and screen separately with a vision-capable model. Each permitted source contributes at most one recent still per request. Check that stopped shares and disabled inputs stay out of requests. Confirm the provider gets no private prompt, tool grants or personal thread history. Only the local **Run privately with tools** button should start a separate tool-enabled task from explicitly typed text.
- [ ] Host three Fiotes on one device. Give a cloud Fiote audio off, a local multimodal Fiote its own endpoint, and a transcriber both reply channels off. Enable **Handoffs** at both ends. Ask the transcriber “Hey Ada, summarize this question” and inspect the text received by Ada. Check a reply beginning with `@name`, ambiguous names, disabled handoffs and a cycle. Each responding Fiote gets at most one turn per chain. A relay carries the request text and leaves the sender’s raw audio and earlier notes behind.

<a id="personal-workflow"></a>

## Personal workflow · Handoff for the agent setting up test rounds

**I want to decide when we work together.** When I call you back, read the completed local and GitHub Actions results, explain every problem you found and discuss the fixes with me. Apply the changes we agree on. Set up the next round, tell me where I can see it finish, then stop. Leave the work to my installed Lince and GitHub Actions. No agent session should stay open to wait, poll, download builds or start another fix cycle.

### Set up my Cell once

This setup is still to be done in my own Cell. Keep the scripts, GitHub integration, Protein view, any custom component and any future agent skill local to my installation. They need no dedicated Fiote feature. The [Stage 0 status](#stage-0-status) and test instructions below describe the project being tested.

1. **Connect the agent.** Fiote can use its native tools with any tool-capable provider. For Codex or another external client, use the same tested Unix desktop as the bridge. In **Fiote → Settings → MCP → Pair an agent**, give each client its own name. Copy TOML for Codex or JSON for a compatible client. Keep the key private, put the updated `lince` on the client's PATH and keep the Cell open. Pairing is independent of the model and thread. Confirm access with `lince_describe` before writing. The previous build connected after a manual environment fix. Verify the new export unchanged before setting up any personal workflow.
2. **Agree on access.** A client setting up the full cycle needs All Records, Read Records, Change Records, Manage Karma and Frequencies, Manage Commands and Execute Commands. Execution lets programs run on the chosen host. A reviewer can instead have read access to selected status Records. Git access, coding tools, workspace permissions and GitHub authentication are separate. Use approved Lince tools for live data. Never edit the owner's database, configuration or Park files directly.
3. **Choose the inputs with me.** Record the checkout, branch, execution Cell, required suites, binary source, evidence directory, polling interval and timeout. Decide whether I will supply the binary or a local Command should fetch the exact artifact. Inspect existing Records, Commands, Frequencies and Rules first. Reuse their UIDs and current revisions so a second setup cannot double the work.

<a id="pairing-check"></a>

### Prove the integration in a disposable Cell

1. Start the candidate `lince` using scratch HOME and XDG directories. Give Codex a private `CODEX_HOME` and the same `XDG_RUNTIME_DIR`. Put the candidate’s directory first on the test client’s PATH. Pair a fresh agent with the [setup grants](#personal-workflow). Keep the exported config private, readable only by the test user. No model sign-in is needed to test the bridge.
2. Use **Copy TOML** exactly as generated. Verify `env_vars = ["XDG_RUNTIME_DIR"]` is under `[mcp_servers.lince]` before `[mcp_servers.lince.env]`. Verify **Copy JSON** with a second client, including the runtime directory when set. The bridge is `lince --mcp-stdio`. The control socket belongs to the running Cell. An absolute path alone did not fix the earlier failure. Retain the directory ownership and permission checks.
3. `codex mcp get lince` only checks parsing. Do not print its private output. The earlier trial used `codex app-server` with `initialize`, `initialized`, an ephemeral `thread/start`, `mcpServerStatus/list` and `mcpServer/tool/call`. Confirm all six tools appear and answer. Expect `lince_describe`, `lince_query`, `lince_read_record`, `lince_release_reads`, `lince_edit_text` and `lince_action`. Inspect the actual Action schemas and use the current read IDs for an existing Record. Retry a write with the same request ID and check that it has one receipt. Reject a stale read and a read ID from a previous connection.
4. Use a scratch status file containing one decimal number. Have the client create a plain Record `@trial-status` at zero, a saved process Command `@reader` running `/usr/bin/cat` with that file’s absolute path as its sole argument, and a two-second Frequency `@pulse`. Save the three text fields of the Karma Rule in order as `freq(@pulse) * query_command(@reader)`, `>=-1` and `@trial-status`. The Frequency drives the poll and this gate includes zero. Change the file to `1 → 0 → -1 → 1`, waiting for each new receipt and reading the Record each time. Do not set the Record quantity by hand during this test. Restart the original scratch Cell midway and reconnect.
5. Run the same setup through a native Fiote with fresh slugs. Distinguish scripted calls from a real model choosing them. Try invalid numeric output after a pass and confirm the old sample is no longer current. Exercise disconnect, reconnect, access changes and revocation with a live client. Pause the schedule and remove the scratch configuration and Cell. Record only redacted outcomes. The personal installation remains a separate decision.

### Wire one round

Use `lince_describe` for the current Action schemas. Query `frequency` and `karma_rule` through Protein and inspect saved programs with `inspect-karma-commands`. The relevant writes are `save-karma-command`, `create-frequency`, `save-karma-rule` and `save-protein`. Record their IDs so either Fiote or Codex can pick up the same setup.

- **Give each attempt an identity.** For example, create a parent Record `@fiote-17` and one child per required check, such as `@fiote-17-local` and `@fiote-17-actions`. Start each quantity at `0`. Keep the full commit SHA, run ID and attempt, binary identity, timestamps and evidence paths with the round. Give retries fresh directories under `target/` and keep earlier evidence. Store scripts outside `target/`.
- **Start Actions once.** Use the [Fiote workflow](../../../.github/workflows/fiote.yml) on a `fiote-*` push or dispatch it explicitly on `main`. The optimized desktop trial is a separate dispatch. Match the run to the intended SHA. If the run ID is still pending when you stop, leave a Command to find it by workflow, ref and SHA. Have Lince fetch the matching artifact only if we chose automatic download.
- **Start the local suite once.** Save an ordinary Command that runs the [binary suite](#run) from the matching checkout with the matching test agent. For example, use `bash .github/test-fiote.sh binary "$bin" --agent "$peer" --out "$out" --attempt "$attempt"`. Trigger it explicitly with `run-karma-command` or have a Karma rule call `run(@runner)` when the verified binary arrives. Use a per-attempt lock and a completion file so repeated ticks cannot relaunch it. Keep the installed scheduler separate from the candidate. Use scratch HOME and XDG directories for tests, keep credentials out of the child environment and logs, and run any local Cargo commands through a Nix shell.
- **Collect the evidence.** Save exit status, stdout, stderr, `fiote-cases.json`, `fiote-pictures.json` and pictures. Keep the Actions URL, job conclusions, logs and artifact names alongside them. Use a Frequency for short status checks. A shell script or `awk` can read local results, and `gh run view` can read the pinned Actions run. Keep diagnostic text separate from the numeric result.
- **Publish the result.** Have each status Command print exactly one number and exit successfully when it has classified the check, even for a failed test. Use `query_command(@reader)` for a fresh reading. A Karma rule should carry that value into the corresponding Record's quantity, including zero. A failed query can leave an old Signal intact. In `inspect-karma-commands`, `sample` is historical. Check that `latest_numeric.current` is true, the request matches this poll and `finished_at` is recent before accepting its value. The request identifies the poll. The attempt identifies the suite being polled. Surface stale checks, missing evidence, cancelled runs and timeouts as problems with a reason. If a build fails, mark dependent tests blocked so they cannot wait forever.

| Quantity | Individual check | Whole round |
| --- | --- | --- |
| `0` | Waiting or running | At least one required check is still pending |
| `-1` | Failed, blocked or inconclusive | All checks ended and at least one needs attention |
| `1` | Passed with evidence | Every required check passed |

**Show me when to call you.** Save a Protein that lists the current round and its checks with readable names, quantities and links or paths to evidence. Use Karma to update the parent, stop polling finished checks and optionally notify me once when the parent leaves zero. Check for pending work first. A local failure while Actions runs leaves the parent at `0`. Both `-1` and `1` mean **ready for review**.

**Hand it back.** Demonstrate a pass, a failure and a retry without overwriting earlier evidence. Leave me the Protein name, how to pause the Rules and a short message I can reuse. Disconnecting an MCP client leaves saved automations running.

> Round 17 is ready. Read its Records, local reports, pictures and Actions logs for the recorded SHA. Summarize failures, skipped checks and missing evidence. Discuss fixes with me before editing. After the agreed fixes, schedule the next round and stop.

## Stage 0 status

**22 December 2026 · F4 verification is open.** F1–F3 landed in main with `7c1e8680c`. Start with [the current round](#stage-0), then use the ten F4 checks and the calls checklist. The earlier Phase 0 in Design.md describes the workspace features already built. [Try a card beside Fiote](30-Direction.md) or see the [signed-in trial](30-Direction.md#doit).

[Fixes and remaining tasks](#remaining) · [Start testing](#run) · [Verification queue](#queue) · [Record results](#results) · [Previous evidence](#evidence) · [Code map](#code)

[Design work order](Design.md#plan) · [Original symptoms](#wrong) · [Settled choices](#settled) · [Pages](#pages) · [Parts](#parts) · [Faces and activity](#faces) · [Where everything goes](#ledger) · [F1 Setup](#f1) · [F2 Conversation](#f2) · [F3 Collaboration](#f3) · [F4 Verification](#f4) · [Code map](#code)

**Read this first.** The [results](#results) record the build, measured outcomes and limits of this review. F1–F3 and the control ledger are acceptance criteria. Their original imperative wording describes the intended behavior. An empty box there does not by itself mean missing code. Use the relevant page and control descriptions as you test. No need to replay earlier implementation cycles, open a worktree, recover a scratchpad or start an HTML design exercise.

**What success feels like.** I open Fiote beside Organ, choose my existing account once, start a thread in the Design Record with Design as my usual collaborator and type “Where does adding a contact get confusing?” Design can ask for scoped workspace access and start working here. I can add Research as a regular participant, bring in @Fiote-3 for one message, stop a single reply, pin the conversation and return to the same work tomorrow. After setup and thread creation I think about people, tasks and Records. Model names appear in setup and in New thread. In an existing thread they wait in Thread details. A glance down the sidebar tells me who is in each thread, which ones are moving and which wait for me, before I open any.

**The rule for every pixel.** At rest, something earns its place by helping me read this conversation, write the next message or notice that I am needed. Everything else has exactly one home, with a name I would guess, and the [ledger](#ledger) says where.

<a id="remaining"></a>

## Fiote fixes and remaining tasks

**All ten tasks have candidate fixes.** The checkboxes below track verification of this revision. Five checks run on Actions, one needs a live local model, and four need the intended account, agent or audio devices. See [the previous results and the new build](#results) before marking any complete.

### Checks in the final build

- [ ] **F4.1 · Keep Chat only when switching languages.** A draft now keeps its account and speaker data when redrawn. A return from setup requests fresh data. At 420 × 520, switch to Brazilian Portuguese and confirm **Só conversa para Design** is visible and reserved for the person.
- [ ] **F4.2 · Reach Settings from narrow chat.** A sidebar icon opens **Threads**. The [narrow window case](evidence/fiote/program-narrow.case.in) denies a write, opens **Threads → Settings** and checks the saved program. Expect one chat prompt and no file.
- [ ] **F4.3 · Preserve a hand edit.** After rejecting a stale list, Fiote offers a smaller edit using only the proposed changes. It looks up a button by its actual target. The [shopping case](../../../crates/interface/cases/fiote-shopping.case) keeps **Oat milk** and changes **Apples** and its button to **Plums** and **Hide fruit**. Verify that the two buttons still work independently.
- [ ] **F4.4 · Report the result of a retry.** A confirmed correction at the same revision with the same words should say **Updated after one retry**. Expand **Show 3 steps** to see the rejection. An unrelated success must leave that failure visible.
- [ ] **F4.5 · Keep a manual copy in reach.** **Add copy** brings a native sketch into view beside the original. In the [1280 × 720 restart case](../../../crates/interface/cases/fiote-ollama-reopen.case), edit the copy without zooming and check that each button still acts on its own card.

### Checks with a live model or device

- [ ] **F4.6 · Finish a live list revision.** A model can retry a simpler edit. Four rejected writes without progress now stop the loop even if it varies the wording and inspects the same revision again. Repeat the [shopping request](30-Direction.md#build) with a real model. Ask for Pears and a new button label, toggle the note, reopen and record the actual result. A bounded failure still counts as a failed revision.
- [ ] **F4.7 · Keep a model the account offers.** Automatic selection skips a retired default when the catalog lists alternatives. A recognized model refusal offers **Choose a model** in the thread. With the intended account, compare the saved choice, reopened editor and a new thread’s request. Check that **Ask again** uses the original message after repair.
- [ ] **F4.8 · Use an installed agent after sign-in.** Explicit folder changes now update the saved program and clear its old check. The scripted test now checks the chosen model and folder after restart. Use the installed program’s own login, restart, **Check**, send a message and review the actual permission decisions. A check alone must send no chat prompt.
- [ ] **F4.9 · Make a component with the intended provider.** When the sketch has one clear group, Fiote supplies the group and current revision for a save without resending note text. It still needs a name and a separate copy request. Follow the [signed-in walkthrough](30-Direction.md#doit). Check the hand edit, second change and buttons in both reopened copies. Record any manual repair.
- [ ] **F4.10 · Check live voice.** **Settings → Voice** has a three-second microphone check, **Test speaker** and **Stop test**. Leaving the page stops a test. **Cancel voice permission** also stops the running action that used the grant. Verify levels, audible playback and revocation on the intended devices. Scripted controls cannot measure sound quality.

The [Organ pilot](Design.md#pilot) follows this handoff. Physical Park and the [deferred Geist work](Design.md#deferred-geist) have separate owners.

<a id="run"></a>

## Start on a second PC

1. Read the repository instructions, the Lince rules and Lingua skills, and the [owner's Records](../Lince.lingua) for `@fiote`, `@learn-fiote`, `@step-fiote-inspect`, `@conversations` and `@protein`. Recheck relevant `|>` rules, including header comments. Keep the prepared learning routes usable without credentials. Record changes to this plan in Markdown.
2. Use the existing checkout. No worktrees. Use disposable Cells, scratch HOME and XDG folders for tests and captures. Never write to the owner's Lince data, settings or Park state. Keep Cargo outputs under the repository's `target/`, with source changes outside it. Run every local Cargo command through nix shell. No compatibility shims. Use fake accounts, providers and peers. Keep credentials out of logs, screenshots and fixtures.
3. From the repo root inspect `git status -sb` and `git rev-parse HEAD`. To repeat a recorded run, use its tested revision. For new work, check which Fiote changes are on main before choosing the starting point. Preserve unrelated edits. Record the exact revision under test. No need for the old `fiote-cell` branch. If using a new `fiote-*` branch for fixes, the [Fiote workflow](../../../.github/workflows/fiote.yml) runs on push. It also supports manual dispatch on main. A newer set of checks on the same ref supersedes earlier checks. The optional desktop trial runs separately.
4. Reuse the [three runs already requested](#stage-0). Review all six Fiote jobs, their individual test logs, both case reports and the optimized desktop job. Keep job failures, test failures, blocked dependants and missing evidence separate. Use the [workflow](../../../.github/workflows/fiote.yml) and [build script](../../../.github/test-fiote.sh) for the exact steps.

### Get and exercise the binary

Use Bash from the repository root with GitHub CLI access to the repository, `jq`, Python 3, `tar` and `sha256sum`. Run the following blocks in the same shell. This is the pinned **22 December** round. For a later round replace the SHA and all three run IDs together. The old candidate branch and a rolling release named `main-binary` are unreliable identifiers for this review.

```bash
repo=lince-social/lince
# Last completed review. Replace all four values together for the next candidate.
sha=1ac66959f87a8bb4076c73ac88da61dbde592a77
checks=51199057572
trial=51199063484
release=51199040455
git status -sb
git rev-parse HEAD
git diff --name-only "$sha" --
mkdir -p target
out=$(mktemp -d "$PWD/target/fiote-review.XXXXXXXX")
printf 'Review directory %s\n' "$out"
for id in "$checks" "$trial" "$release"; do
  gh run view "$id" -R "$repo" --json databaseId,attempt,headSha,status,conclusion,url,jobs \
    > "$out/$id.json" || continue
  jq -r '[.headSha,.attempt,.status,.conclusion,.url],(.jobs[]|[.name,.status,.conclusion])|@tsv' "$out/$id.json"
  jq -e --arg sha "$sha" '.headSha == $sha and .status == "completed"' "$out/$id.json" >/dev/null || continue
  gh api "repos/$repo/actions/runs/$id/artifacts?per_page=100" > "$out/$id-artifacts.json"
  jq -r '.artifacts[]|[.name,.expired,.digest]|@tsv' "$out/$id-artifacts.json"
  gh run view "$id" -R "$repo" --log > "$out/$id.log"
done
```

Review differences before using the checkout’s verifier or cases with a candidate. Keep unrelated local work intact. A log for an unfinished or mismatched run is pending or unrelated. Continue the other checks. Check the attempt number if a job was retried. The downloadable interface, reports and pictures usually expire after seven days. Examples and a passing desktop bundle last 14 days. If an artifact is missing, inspect the failed job and use the other **same-SHA** binary for applicable checks. Record the substitution.

```bash
fetch_fiote_artifact() {
  local id=$1 name=$2 folder=$3
  jq -e --arg sha "$sha" '.headSha == $sha and .status == "completed"' "$out/$id.json" >/dev/null &&
    jq -e --arg name "$name" 'any(.artifacts[]; .name == $name and .expired == false)' \
      "$out/$id-artifacts.json" >/dev/null &&
    gh run download "$id" -R "$repo" -n "$name" -D "$out/$folder"
}

fetch_fiote_artifact "$checks" "fiote-interface-$sha" interface &&
  chmod +x "$out/interface/"{lince-interface,lince-acp-test-agent}
fetch_fiote_artifact "$checks" "fiote-report-$sha" logic
fetch_fiote_artifact "$checks" "fiote-pictures-$sha" pictures
fetch_fiote_artifact "$trial" "fiote-desktop-evidence-$sha" desktop-evidence
fetch_fiote_artifact "$trial" "fiote-desktop-test-$sha" desktop &&
  (cd "$out/desktop" && tar -xzf fiote-desktop.tar.gz && sha256sum -c SHA256SUMS &&
   jq -e --arg sha "$sha" '.revision == $sha and .optimized and .features.ui' build-info.json)

platform=x86_64-unknown-linux-gnu
fetch_fiote_artifact "$release" "lince-binary-artifacts-$platform" release &&
  (cd "$out/release" && sha256sum -c "lince-$platform.tar.gz.sha256" &&
   tar -xzf "lince-$platform.tar.gz" &&
   jq -e --arg sha "$sha" '.revision == $sha and .optimized and .features.ui' lince/build-info.json)
```

Use only downloads whose extraction and checks succeeded. Record hashes of the executables used. The interface artifact usually includes its built-in report and four examples. For [the examples alone](30-Direction.md), use `fetch_fiote_artifact "$checks" "fiote-examples-$sha" examples`. If a desktop walk failed, try `fetch_fiote_artifact "$trial" "fiote-desktop-failed-$sha" failed`. Unpack `fiote-desktop-failed.tar.gz` inside that directory and check `SHA256SUMS` and `build-info.json` as above. Use it only to diagnose failures.

**Inspect the reports even when a job is red.** Each run can produce several copies of a report. Check its path, host, case list, step counts, pictures and the first failure in each affected workflow. One failed producer can block several reopens. The test provider intentionally returns some HTTP 500 errors. Correlate them with the failed steps and final state. The two additional review walks bring the expected Linux totals for this checkout to 31 built-in and 68 rendered cases, with overlapping coverage. The separate live trial adds two cases. The source of truth is [verify.py](evidence/fiote/verify.py).

```bash
find "$out" -type f \( -name fiote-cases.json -o -name fiote-pictures.json -o -name fiote-live.json \) \
  -exec jq -c '({file:input_filename,host,passed,failed,total,stopped}),
    (.cases[] | select(.passed != true or .steps_run != .steps_total or .failed_steps != 0)
    | {case,steps_run,steps_total,failure,failures})' {} \;
```

**Choose a binary.** Start with `bin="$out/desktop/lince"` for live testing. Use `bin="$out/interface/lince-interface"` for quick scripted reproduction. The normal package is `bin="$out/release/lince/bin/lince"`. Compare the packaged and trial hashes before deciding which scenarios to repeat. `lince-acp-test-agent` is a scripted external program used for agent cases. It is separate from the desktop executable. Both the optimized app and interface include the `drive` command. Neither requires installing the candidate over the owner’s Lince.

On NixOS, if the downloaded ELF needs a local loader, use `patchelf` from a Nix shell on the downloaded copy only. Copy the interpreter and RPATH from a working native Lince binary built for this machine. Make Vulkan available to the headless host through the local Vulkan loader and driver libraries. Record any local patch, GPU and driver. Keep GitHub authentication outside the disposable Lince session.

<a id="wayland-checks"></a>

### Check a real window and another clipboard client on Linux

Run [wayland.py](evidence/fiote/wayland.py) from the repository root with a windowed `lince` binary. It starts private headless Sway at 1440 × 960, supplies a temporary HOME, XDG directories and Cell, and drives the window with the existing virtual pointer and `wtype`. It uses `grim` to compare menu regions and `wl-copy` and `wl-paste` to check both directions. The opening steps assume a fresh desktop and default layout.

Use Sway, wtype, grim, wl-clipboard and Python 3 on PATH. On NixOS, enter `nix shell nixpkgs#sway-unwrapped nixpkgs#wtype nixpkgs#grim nixpkgs#wl-clipboard` if needed. Set `bin` to the executable or its launcher. If the host Mesa needs a newer glibc than the binary, select a matching Vulkan driver in the launcher. The review used the interface shell’s Mesa lavapipe driver.

```bash
nix develop .#interface -c env CARGO_TARGET_DIR="$PWD/target" \
  cargo build --locked -p lince-compositor --features demo --bin virtual-pointer
nix develop .#interface -c python3 -B institute/trails/design/evidence/fiote/wayland.py \
  "$bin" "$PWD/target/debug/virtual-pointer"
```

The test sets a private bus address with no portal to exercise the fallback launcher. It compares hashes of the URL handed to the launcher, the system clipboard and **Open again**. Add `--chromium` with Chromium and xdg-utils installed to run real `xdg-open`, read the address bar and paste into a second browser window. Chromium uses an isolated profile with a closed proxy and disabled name resolution. The test sends a decline to the local callback, checks that starting over creates a fresh URL and cancels the new attempt. It needs no account.

### Run the full suite on one executable

Use a new directory and attempt for each binary or retry. Keep the chosen path and digest. For the release package, select the ACP peer from a verified download of the same commit. If the peer is missing from both downloads, build it in the project Nix shell from matching sources with `nix develop .#interface -c env CARGO_TARGET_DIR="$PWD/target" cargo build --locked -p lince-fiote --features test-agent --bin lince-acp-test-agent` and use `peer="$PWD/target/debug/lince-acp-test-agent"`. A missing peer blocks agent acceptance. Continue the independent built-in cases.

```bash
bin="$out/desktop/lince"  # Change this for an interface or packaged run.
peer="$(dirname "$bin")/lince-acp-test-agent"
if [[ ! -x "$peer" ]]; then peer="$out/desktop/lince-acp-test-agent"; fi
if [[ ! -x "$peer" ]]; then peer="$out/interface/lince-acp-test-agent"; fi
reports=$(mktemp -d "$out/attempt.XXXXXXXX")
attempt=$(basename "$reports")
printf '%s\n' "$sha" "$attempt" > "$reports/identity.txt"
sha256sum "$bin" "$peer" >> "$reports/identity.txt"
options=()
# For a dedicated tool-capable Ollama server, set options=(--ollama-port 11435).
if [[ -x "$bin" && -x "$peer" ]]; then
  rc=0
  bash .github/test-fiote.sh binary "$bin" --agent "$peer" --out "$reports" \
    --attempt "$attempt" "${options[@]}" >"$reports/stdout.log" 2>"$reports/stderr.log" || rc=$?
  printf '%s\n' "$rc" > "$reports/exit-status"
  tail -n 10 "$reports/stdout.log" "$reports/stderr.log"
  python3 -B institute/trails/design/evidence/fiote/attempt.py \
    "$reports/fiote-status.json" "$attempt" --max-age 7200
else
  printf 'Blocked. Check the executable and the ACP peer in %s\n' "$reports/identity.txt"
fi
```

For a separate status Command, save the literal report path and attempt ID with the round. Run `python3 -B institute/trails/design/evidence/fiote/attempt.py "$reports/fiote-status.json" "$attempt" --max-age 7200` once the runner has started. Choose the age in seconds to cover the expected run and polling interval. The [reader](evidence/fiote/attempt.py) emits only `0` while running, `1` for a matching fresh pass and `-1` for a failure or unusable evidence. The deadline applies to the start of running attempts and the end of completed attempts. A killed runner eventually expires. Each retry needs its own directory and attempt.

[The runner](evidence/fiote/verify.py) uses a fresh home and XDG directories under the system temporary directory or `TMPDIR`. It compares the executable’s built-in Fiote cases with the checkout, then draws the conversations, settings, permissions, components and restarts. The scripted provider and agent run locally. The agent records which folder opened, what it wrote, and how many prompts it received. A rejected write must leave no file. Login and connection checks must send no prompts.

The block above writes to `$reports`. If `--out` is omitted, use the printed directory under `target/`. Inspect `fiote-cases.json`, `fiote-pictures.json` and the pictures under each case’s name. A stale case list, incomplete run, missing picture, failed assertion or unexpected agent action fails the command. The two Fiote workflows use this runner for the drawings and their own built-in reports. Verify the normal package separately.

**If the ACP peer is unavailable**, this runs the independent built-in cases. It also gives a disposable environment for driver diagnostics. Use a separate directory for each invocation. A pass here covers only the built-in cases.

```bash
(
  set -eu
  scratch=$(mktemp -d)
  trap 'rm -rf -- "$scratch"' EXIT
  export HOME="$scratch" TMPDIR="$scratch" XDG_CONFIG_HOME="$scratch/config"
  export XDG_DATA_HOME="$scratch/data" XDG_STATE_HOME="$scratch/state"
  export XDG_CACHE_HOME="$scratch/cache" XDG_RUNTIME_DIR="$scratch/run"
  mkdir -m 700 "$XDG_RUNTIME_DIR"
  unset LINCE_DATA_DIR LINCE_INTERFACE_DATA DISPLAY WAYLAND_DISPLAY
  export RUST_MIN_STACK=33554432
  independent=$(mktemp -d "$out/built-in.XXXXXXXX")
  printf 'Independent report in %s\n' "$independent"
  "$bin" drive --host null --suite fiote > "$independent/fiote-cases.json" 2> "$independent/driver.log"
)
```

**Live trial.** Use an isolated loopback Ollama server with one installed, tool-capable model. The reference was `lfm3:latest`, LFM3 1.7B Q4_K_M. Record the exact model digest and the port from the dedicated server’s `/api/tags`. Keep the server’s HOME and XDG paths disposable. Never stop an existing personal server. Set `options=(--ollama-port 11435)` in the block above before the run, using the actual port. The [live case](evidence/fiote/live-list.case.in) waits for Stop to disappear and then checks the final message, fields and buttons. Its per-wait timeout is 600 seconds and its case limit is 1,500 seconds. Capture the time of the verified edit independently of the reply time. Inspect `fiote-live.json`, `fiote_live_list/` and `fiote_live_list_reopen/`.

The [reopen walk](evidence/fiote/live-list-reopen.case) checks persistence across a process restart. A true offline claim also needs the provider unavailable. For independent diagnosis, prepare a temporary copy of the live case outside `target/` with `@port@` replaced, use a fresh scratch HOME, XDG directories and TMPDIR, and run `"$bin" drive --keep --host headless --pictures "$reports"` with that case and the reopen file. Keep the original scratch Cell for the offline check. If the producer failed, the driver can block its dependent reopen. Report that dependency separately. Check the retained original Cell with the dedicated server stopped, without copying its database to another location. Do this before the scratch shell exits. The full verifier removes its temporary home on exit.

For a retained run, redirect the first driver’s JSON to a new file. Read `.kept` from that report and verify that the path belongs to this attempt under the same scratch `TMPDIR`. With `root` set to that path, check that `$root/home/fiote-live/cell` exists. Use `$root/home` for HOME and its `.config`, `.local/share`, `.local/state` and `.cache` for the corresponding XDG directories. Keep the scratch runtime directory. Create a new case directory with `offline=$(mktemp -d "$root/offline.XXXXXXXX")` and run `"$bin" drive --one "$offline" --host headless --pictures "$offline" institute/trails/design/evidence/fiote/live-list-reopen.case`. Inspect `$offline/result.json` and save redacted evidence outside the scratch directory. Record whether the offline check actually ran. Remove scratch tokens and Cells when done.

The [four walks](evidence/fiote/) currently request 13 pictures per preset. Compare the 52 original views across Dark, Light, Comfy Pink and Moss. Inspect the rendered text, geometry and interaction states. A successful walk establishes reachability only. Extend the walks or add focused fixtures for missing states. Keep extra views identifiable separately. Add new bundled cases to [the suite](../../../crates/interface/src/driver/suite.rs). Collect all failures for discussion. After approval, fix related issues together and repeat the affected captures on the next build.

<a id="queue"></a>

## Earlier verification queue and regression reference

Use the [current handoff](#stage-0) to choose what to run next. These cycle 6 checks and earlier checkmarks describe their original revisions.

### 1. Nine fixes from cycle 6

Cycle 5 preceded these changes. Confirm each change on a fresh build. Capture long instructions, an unconfigured account, a Fiote that cannot reply and an overflowing provider list explicitly if the default walk skips them.

| ID | Pass condition | Where to look |
|---|---|---|
| D12 | Instructions stops growing at six lines. The scroll hint appears only when content overflows. | Settings → Fiotes → a Fiote, `overflows` |
| M5 | Fields, pickers, combos, To, In and Message have one consistent height per preset. Measure them. Pink previously ranged from 34 to 41 px, Moss from 34 to 38. | `value_height` and the Boards composer's `field_height` |
| D6 | The gap after the final button row matches other section gaps. | Advanced and Thread details → Folders / Who answers, `last_buttons` |
| D7 | Placeholder contrast is consistent and distinct from typed text. | Settings, New thread and composer, `PLACEHOLDER` mix 10 |
| E1 | Repair buttons align with the text column. | Who answers |
| E2 | One consistent “Off · Needs a provider” label. | `Lacks` and all affected rows |
| E3 | Missing account shows one sentence and one action. | Empty conversation |
| E4 | The open overflow menu clears the underlying text. | Conversation header and narrow layout |
| E5 | “N more not installed ›” aligns with the provider column. | Add provider, `list_end` |

### 2. Resolve known defects and missing evidence

- [x] **Combo spacing.** In [quiet_combo](../../../crates/fiote-castle/src/session.rs), reading `layout_of` and setting the scaled layout again can scale the gap twice. Compare a preset with a non-unit padding ratio against [Settings parts](../../../crates/fiote-castle/src/session/settings/parts.rs). Construct the layout from unscaled values. Check measured gaps in all presets.
- [x] **Dropdown marker.** Share the duplicated `MARKER` and `MARKER_GLYPH` constants between those two files. Keep the 12 px marker aligned and verify it once per preset.
- [x] **D5.** Add a `tree` step while Voice is open. Measure actual text button hit areas against the 30 px target. A screenshot cannot establish pointer reach.
- [x] **Item 25.** Follow [the scripted tour](../../../crates/interface/cases/fiote-tour.case) to give a thread its own model. Capture **Use Fiote's settings again** in Thread details. Activate it and verify the effective choice reverts for that thread only after reopening.
- [x] **Original save complaint.** Follow [F1](#f1) with a scripted account. Compare the edited field, durable value after restart and next request independently. Check rejection and recovery. Check that the [Protein filter](#f2) opens with readable choices, selects and clears, including repeated history refreshes.

### 3. Finish F4 with disposable participants

- [x] Check the [F4 matrix](#f4) against this SHA, including keyboard navigation, idle frames, control inventory, failure and retry, separate participant cancellation, persistence and the prepared learning route. Use the [code map](#code) to find existing coverage before adding fixtures.
- [x] On a drawing session measure the face redraw area, rate and idle behavior. Exercise reduced motion and the four presets. Check peer writing visibility with one authorized and one unauthorized prepared peer.
- [x] Exercise the asking strip with questions and permissions together. Verify actor, scope, answering one independently, expiry, Stop and revocation. Keep person-only choices under human control.
- [x] Rehearse the [workspace scenario](Design.md#acceptance) with a scripted tool-capable provider and disposable Cell. Reuse the [native field guide](30-Direction.md#contract). Verify two editable notes, neighboring sketch, interruption, preservation of human edits, save, independent copy and targeted undo. If the existing scripted tour cannot invoke tools, add a focused fixture or record the precise missing capability. A normal text reply does not prove this path.

**Scope.** M10 is accepted. At 1600 × 900 a 420-wide Sand plus 24 gap cannot fit beside the centered 880-wide Castle without a small pan. Keep the Sand beside the Castle. Track the common window edge (N25), bottom toolbar, accent frame and lower-left triangle separately. The dark backdrop behind transparent animated GIFs belongs to [media](../../../crates/interface/src/adapter/media/video.rs), where the handoff suggested checking `MediaSource::transparent`. Leave unrelated rendering work outside this stage.

<a id="results"></a>

## Record results and pass the build to the owner

Append dated entries here. Include the tested SHA, Actions link, six job results, case report, machine and presets, each issue ID, expected and observed measurements, evidence location, fixes and rerun results. Keep durable redacted evidence or a checked-in summary for the next PC. A temporary path or an expiring artifact alone cannot carry the handoff. Never commit binaries or private data. List blocked or unrun checks, their exact prerequisites and who can finish them.

**Exit.** Verify the agent-testable items above on the candidate build. Discuss reproducible failures with the owner, batch the approved fixes and repeat affected tests on the next build. Report any remaining blockers explicitly. Give the owner the exact build and [signed-in steps](30-Direction.md#doit) for **stage B**. The personal account, real-provider workspace acceptance and [Organ pilot](Design.md#pilot) belong to the owner. Leave [Geist and physical Park verification](Design.md#deferred-geist) deferred. Neither is required to start this work.

### What to return to the owner

Report the exact revision and binary, job and attempt URLs, passes, failures, skips, blocked dependants and evidence paths. Group failures by probable cause. For each, include the shortest reproduction, expected and actual outcome, impact, recommended fix and a regression check. Distinguish a provider mistake from what the host allowed, persisted or told the person. Flag any live test that needs the owner’s device, account or permission. Keep unapproved changes out of this review.

After agreement, batch the fixes and regression tests. Push only the intended changes. For a new approved push to `main`, verify the remote commit and use both manual dispatches below if they have not already been started. A push to `fiote-*` starts the ordinary checks automatically. Only a push to `main` starts the normal rolling release in this cycle. A diagnostic rebuild of a missing release can use `build.yml` with `publish_release=false` against a ref resolving to the intended SHA.

```bash
gh workflow run fiote.yml -R "$repo" --ref main -f desktop=false
gh workflow run fiote.yml -R "$repo" --ref main -f desktop=true
```

Verify the new runs’ `headSha` values against the pushed commit, update the handoff with the run IDs, and stop. Do not wait for a build or keep a background task alive. If a local build would add coverage, give the owner the exact Nix command and output path. Run interactive acceptance together when automated checks stop uncovering useful issues.

**Optional local fallback for a later round.** If a local desktop will help, give the owner the command below from the repo root. Record the checkout and relevant differences first. This produces `target/debug/lince` and `target/debug/lince-acp-test-agent`. Use them together with the same verifier. Record them as a local debug build. They cannot establish the performance or packaging of a release.

```bash
nix develop .#interface -c env CARGO_TARGET_DIR="$PWD/target" \
  cargo build --locked -p lince --bin lince --features instinct,park \
  -p lince-fiote --features lince-fiote/test-agent --bin lince-acp-test-agent
```

<a id="round-evidence"></a>

<a id="wayland-results"></a>

### 23 December 2026 UTC · Clipboard, browser and recipient menus

[Candidate `1ac66959f`](https://github.com/lince-social/lince/commit/1ac66959f87a8bb4076c73ac88da61dbde592a77) passed all six [Fiote jobs](https://github.com/lince-social/lince/actions/runs/51199057572), the [optimized desktop trial](https://github.com/lince-social/lince/actions/runs/51199063484) and the [release build](https://github.com/lince-social/lince/actions/runs/51199040455). Both reports passed 31/31 logic cases (2,768 steps) and 68/68 rendering cases (6,921 steps). The Linux x86-64 trial and release executables had different hashes. Both were verified and tested on NixOS using copies with the local ELF loader and runtime library paths. Local tests passed for the Castle (40), Stage clipboard (7) and verifier (4). The Castle’s formatting check still reports prior differences. Strict Clippy reported 22 issues in unchanged files.

| Check | Result |
|---|---|
| External clipboard | The installed `f3e7472cb` failed store copy, paste then type and copy back, and **Copy link**. The trial and release passed all three with private Wayland clients. |
| Browser | Real `xdg-open` launched isolated Chromium on both revisions. Only the candidate passed the separate paste check. In a separate test with a simulated portal, cancellation stopped the launch and a failed request used the fallback. The owner’s report of a missing tab did not reproduce with the isolated browser. Live authorization and the owner’s desktop routing remain unverified. |
| Recipient menus | A second click and Escape closed both menus. New thread allocated 112 px for three rows and omitted two 8 px gaps. The new 128 px height fits the last row. Clicking its bottom edge failed with the previous calculation and passed with the correction. Verify the changed pixels on the next desktop build. |
| Discovery | On the local build, typing `astr` found a model served by a loopback Ollama fixture. Adding a second model and clicking **Refresh models** made it selectable. The fixture received the selected ID and returned a streamed reply. OpenRouter reached the key field. Live provider credentials and real inference were outside this run. |

### 22 December 2026 UTC · Evidence for the next review

**Candidate `7e74bc903`.** On Linux x86-64 the final local `lince-fiote` library run passed 106 tests, with five opt-in tests ignored. Four Python verifier tests passed. The driver parsed `shopping_retry`, `shopping_send` and `shopping_saved`, 93 steps each. Parsing did not exercise those walks. The local Cell test timed out during compilation. The [Actions Cell job](https://github.com/lince-social/lince/actions/runs/51109168279) subsequently passed. The [run table](#stage-0) records the cutoff for these observations. Confirm final outcomes and inspect the actual artifacts on return. Candidate-specific live model, generated client export and two-device acceptance remain open. On the original machine, `target/fiote-tests.dm6ftXm2/updated.log`, `cell.log` and `case-list` under that directory cover the local checks.

**Baseline, before the seven fixes.** The [optimized desktop at `64dde6361`](https://github.com/lince-social/lince/actions/runs/50934293059) and a local review of [release `78b1961cd`](https://github.com/lince-social/lince/actions/runs/50937785938) each passed 31 built-in and 66 rendered cases. The local debug binary passed all 31 across two attempts. The second attempt completed the 11 cases affected by a temporary storage error. None of those passes verified the current patch. The additional 27 scripted editing trials included controls and repeats. They compared actual canvas state with the reply. The temporary provider scripts are gone. Use [the seven reproductions](#stage-0), the checked-in runtime tests and the new desktop walks to repeat their findings.

| Earlier trial | What actually happened |
|---|---|
| Real LFM3 | The model created and saved the list. At 03:35:31 UTC the manual edit was visible. The first follow-up used the old revision. After inspection it tried to recreate items, then wrote the correct linked pair at 03:43:36. Both subsequent attempts to restore Milk were rejected. At 03:45:20 the thread showed failure. The final confirmation could no longer arrive. The tester stopped that wait, so the driver reported termination and blocked the dependent reopen. With the server stopped, a separate 26-step reopen on the original Cell passed both toggles. The misleading thread error persisted. |
| Scripted edits | A matching `from_text` could overwrite Oat milk. A button-first request stopped before updating Apples. Wrong labels, a wrong target and unrelated edits were accepted. A provider could report success after inspection or a refused write. A save, another inspection or changing “Use” to “Send” switched a simple rename from two tools to 15. Repeated invalid lookups duplicated the stop message. |
| Codex CLI 0.179.0 | A disposable configuration matching the old exporter parsed but failed the MCP handshake. Forwarding `XDG_RUNTIME_DIR` exposed all six tools. The earlier test reconstructed the fields and did not exercise clipboard transfer. Repeat with the new export unchanged. |
| Integrations | Codex with runtime forwarding and native Fiote with a scripted provider each configured a real Command, Frequency and Karma Rule. Both observed `1 → 0 → -1 → 1`. A JSON-RPC client reconnected after restart. Stale reads were rejected. Eleven status readings covered freshness and invalid output. Four slow-provider checks distinguished Stop from Cell shutdown across restarts. No personal dashboard or installation was created. |

Local evidence, if still available, is under `target/fiote-64dd.DUCkNK/report/`. Use `findings.md`, `edits.csv`, `integration.txt`, `live.txt`, `suite.csv` and `images/`, or the adjacent `fiote-results.zip`. Keep the summary above when moving to another machine. The earlier runs leave microphone and wake quality, live multimodal calls, authenticated cloud providers, installed agent coding and the signed-in component walkthrough open.

### 21 December 2026 UTC · Regressions in the merged package

[The Linux package at `c33d24446`](https://github.com/lince-social/lince/actions/runs/50821897386/artifacts/17458287709) passed 25 of 26 built-in cases and 37 of 39 rendered cases. The three failures all tested an inactive account from a second Fiote. The account action lost the Record that had saved the connection. The [account case](../../../crates/interface/cases/fiote-accounts.case) now runs on the merged executable too.

An additional refusal test exposed **Choose a model** opening an empty page with **To → Automatic**. [The new case](../../../crates/interface/cases/fiote-repair.case) changes the actual speaker’s model, retries the original message once and verifies the choice after restart. [The catalog case](../../../crates/interface/cases/fiote-catalog.case) tests an empty refresh followed by a manual model identifier. The live model `lfm3:latest` built a working list but repeatedly sent its old Milk text after a hand edit. The [scripted list](../../../crates/interface/cases/fiote-shopping.case) now reproduces that second request as well as the first rejection.

### 21 December 2026 UTC · Final candidate for the ten Fiote tasks

**Where to get it.** Open [Fiote runs for this branch](https://github.com/lince-social/lince/actions/workflows/fiote.yml?query=branch%3Afiote-stage-0-candidate) and match the commit to the branch tip. The push runs six checks. The desktop trial builds and checks the optimized Linux x86-64 app. Its passing download is `fiote-desktop-test-<revision>` and contains `fiote-desktop.tar.gz` with `lince`, four example Castles, the report and checksums. It stays available for 14 days. A `fiote-desktop-failed-` archive is for diagnosis only. See [download and verification](#run).

**Status at handoff.** [The implementation at `7394eb5f0`](https://github.com/lince-social/lince/commit/7394eb5f05f2cc22383bcb25fa860e51629ec505) covers the [ten fixes](#remaining). Local `cargo check --tests` in the Nix shell passed for Fiote, its Castle, Boards, Cell and Interface, including a separate check of the final provider code. The commit following it adds this guide and screenshots. Use that tip for the matching Actions artifacts. The final Actions results and a new live model session are unconfirmed. The previous run below describes the earlier code. The live list follow-up previously timed out, and the signed-in and hardware checks remain open.

### 21 December 2026 UTC · Last completed run before the ten fixes

[Actions on `6d3436525`](https://github.com/lince-social/lince/actions/runs/50800771274) passed five jobs. Check passed, Cell passed 149 tests, Coverage 3 and Castle 250. Cases passed [26 of 26 on the null host](https://github.com/lince-social/lince/actions/runs/50800771274/artifacts/17439428532) in 2,523 steps and [39 of 39 on the drawing host](https://github.com/lince-social/lince/actions/runs/50800771274/artifacts/17440592374) in 4,328 steps with 184 images. Interface passed 50 tests, skipped one and failed one. Changing language in a narrow draft lost **Só conversa para Design**. That failure led to F4.1. The [four offline examples](https://github.com/lince-social/lince/actions/runs/50800771274/artifacts/17440052461) and [test interface](https://github.com/lince-social/lince/actions/runs/50800771274/artifacts/17439511723) predate this handoff.

**What the passing cases missed.** The shopping run preserved the hand edit and changed the second note, but the collapsed transcript still described the rejected attempt as the outcome. The earlier copy test also zoomed out three times before reaching the new card. The revised cases check the collapsed and expanded transcript, a renamed button and the initial view after copying. The earlier drawing run included 83 steps for program sign-in and restart, 50 in narrow chat, 123 for shopping and restart, and 45 in each Protein filter case. Matching settings fields measured 34 px in Dark and Light, 42 in Pink and 38 in Moss. The focused local checks on the earlier changes passed 19 tests and two repeat interruption checks. The new sidebar glyph passed the local icon rasterization test.

### 21 December 2026 UTC · Returning to a draft and revising a list

**Saved agents.** On [`3c7199b20`](https://github.com/lince-social/lince/actions/runs/50792429958) Check passed. Cell passed 148 tests, Coverage 3, Castle 247 and Interface 49. The [null host](https://github.com/lince-social/lince/actions/runs/50792429958/artifacts/17435098357) passed 26 cases in 2,502 steps. The [drawing host](https://github.com/lince-social/lince/actions/runs/50792429958/artifacts/17437260676) passed 37 of 38 in 4,257 steps with 184 captures. Both archives matched their GitHub digests. The saved program offered **Browser login** after restart and returned **Ready**. The only failing case looked for **Models · Small** as a row. The image and control tree showed a button in the agent's short dropdown. The case now presses the button and checks the choice in a fresh session.

**Local checks on the downloaded `3c7199b20` interface.** With the corrected button step, sign-in and restart passed 92 steps on each host. The test program logged four new sessions, one sign-in, two applications of [Models · Small](evidence/fiote/agent-model.png), one logout and zero chat prompts. The settings and service cases passed 169 steps. On the drawing host, 14 other cases passed 1,303 steps, covering accounts, chat, persistence, lists and workspace edits. The separate program conversation and restart passed 140 steps, including answering a question and approving or refusing a file write. In an extra 420 × 520 replay, the conversation worked through the answer. The wide layout script then tried to press **Settings** with the sidebar closed. At this width, open **Threads** first.

**Two timing problems.** On the downloaded `f3b11dd93` interface, one provider setup click did nothing. I could not repeat it in 15 more launches. The Castle test reproduced the lost press by delivering the dashboard while the button was under the pointer. The same button's binding changed from generation 1 to 3. The panel now keeps that binding when its advice and action stay the same. A separate quick Enter at 420 × 520 reopened setup after saving a standalone program in two of six runs with discovery and two of four direct saves. New thread now waits for the current speaker and accounts. Both Castle regressions passed locally. The [narrow program case](evidence/fiote/program-narrow.case.in) checks for one prompt and no file after denial.

**A live follow-up.** The local model returned a malformed list twice on one attempt. On a new attempt it placed editable Milk and Apples notes beside the conversation, each above its own Buy button. I typed **Oat milk** and asked for Pears and a new button label on the second item. The revision check blocked the old list. The model saw Oat milk on inspection but tried to recreate all four pieces, including the old Milk. It alternated between invalid requests until the ten-minute wait expired. The hand edit survived. The second item did not change.

**Preserving changes.** Fiote now stops an alternating retry when the same write fails the same way twice. At that revision, a successful operation or a fresh inspection allowed another attempt. The desktop remembers what this Fiote wrote to a note. A later inspection marks an intervening edit. To replace it the tool has to supply the exact current words along with the new ones. A failed replacement rejects the entire batch. The [shopping case](../../../crates/interface/cases/fiote-shopping.case) attempts the old list with a fresh revision, then requests just the change to the second note. A new note or label can also specify its button in the same request. Lince creates a separate square with a local link, so the person can still move, edit, save and copy the pieces.

### 21 December 2026 UTC · Sign-in after a restart

**Optimized desktop.** [The trial on `f3b11dd93`](https://github.com/lince-social/lince/actions/runs/50786160650) passed 25 of 26 cases on the null host and 35 of 36 on the drawing host. Both [reports](https://github.com/lince-social/lince/actions/runs/50786160650/artifacts/17437694151) show the same service check. Switching services clears the message and keeps its label. The case expected the label to disappear. The assertion for empty text passed on `3c7199b20`. This trial produced evidence only.

**Saved program.** On `8ab463b49` I could sign in by clicking **Discover agent** before saving. When I saved directly or restarted, **Check** reported that authentication was required but the page offered no way to sign in. It also called the program unreachable and reported four settings missing before it could read them. The [save](evidence/fiote/program-login.case.in) and [reopen](evidence/fiote/program-login-reopen.case.in) cases exercise that path with the in-tree program. Opening the account now reads its saved state. **Check** starts the program and keeps the sign-in methods it advertises, even if it refuses to open a session. After sign-in, **Check** refreshes the settings. A different account's check cannot supply these controls.

**Folder access.** The [next Interface run](https://github.com/lince-social/lince/actions/runs/50785273752) on `f3b11dd93` reached **Browse and add directory** and failed there. The fixture opened an existing account without a saved executable. The test now supplies a saved program with an advertised logout method. The normal program walk checks that a program without that method has no **Log out of agent** button.

**Second agent run.** On that revision Check passed, and Cell, Coverage and Castle passed 147, 3 and 245 tests respectively. Interface passed 48 and failed the folder check. The [null report](https://github.com/lince-social/lince/actions/runs/50785273752/artifacts/17431993775) passed 25 of 26 cases in 2,502 steps. The [drawing report](https://github.com/lince-social/lince/actions/runs/50785273752/artifacts/17432659035) passed 35 of 36 in 4,173 steps with 179 captures. The two agent cases passed 139 steps, including closing while waiting for permission, reopening without an interruption warning, refusing a write, answering a question and checking the saved account.

**The service form.** Both reports failed on the same assertion. The driver could locate the last box of the empty **Connect status** label after it left the layout. The four captures showed no old message. The case now checks the message itself. A Castle test checks the label has left the layout and reads the real masked field to verify the previous key was discarded. The driver deliberately conceals secret values.

### 21 December 2026 UTC · Agent programs and switching services

**Closing a conversation while the agent waits.** The [first run with the additional agent walks](https://github.com/lince-social/lince/actions/runs/50777984228) passed Check, Coverage and Castle on `8ab463b49`. Three jobs caught failures. The Cell waited for an interrupted reply to save while holding the write access that reply needed. The shutdown test failed at the same assertion locally and in Actions. Releasing the write access before waiting let the reply finish. With the in-tree agent, the three selected session tests passed, including the interruption test, which also passed twice more on its own.

**Finding the agent form.** Save used to be out of reach in a long disclosure. **More ways → Another agent program** now opens a separate page. That changed the way back, so the old Settings walk failed while the other 24 passed. The [updated walk](../../../crates/interface/cases/fiote-settings.case) checks both Back and Escape, restores focus to the right button and reopens the form with Enter. A separate 420 × 520 test catches error messages and draft fields crossing between forms. The agent scan reports progress beside its own results.

**Checking sign-in controls.** The Interface test expected **Copy agent sign-in link** and **Log out of agent** at the same time. The [updated fixture](../../../crates/interface/src/geist/coverage_tests/voice_tests.rs) sends a pending sign-in, followed by a completed sign-in with the old URL still present. Only the first should offer Copy and Cancel. Only the second should allow the person to log out. Both checks retain the assertions that a stale control cannot be used to take those actions on the person's behalf.

**Switching providers.** In three local trials with `ee1547e91`, I switched from Ollama to Amazon Bedrock after an error, during a delayed error and during a delayed success. The first two left the Ollama diagnostic over the new key field. The third closed the new form. The [service walk](../../../crates/interface/cases/fiote-services.case) checks both a second result under the same search and a new search. A Castle test delivers each late result to the original request while the second form has a draft key. It checks that the accounts update and the new form keeps the draft.

**Shopping by request.** The local model answered “Make me a shopping list right here with Milk and Apples. I want to edit each item and hide it when I buy it.” On `ee1547e91` it sent both notes first, gave both buttons the label **Buy** and added two empty labels. On `523380526` it chose **Buy Milk** and **Buy Apples** but also added two static labels saying **Hidden**. Replaying each actual edit took 117 steps, including changing the notes to **Oat milk** and **Pears**, hiding them independently and checking the edits after restart. Automatic layout now pairs a button with its target before deciding where to wrap a list. Explicit coordinates still win. The blank workspace example shows the two pieces needed for an editable item.

On `8ab463b49`, the same short request produced [two editable notes with their own buttons beside the conversation](evidence/fiote/shopping-beside.png) on the first edit. I replayed the exact edit and checked both buttons, the changed text and a restart in 117 steps. Different models can pick different words or layouts.

**A second live copy.** On `523380526` I changed **Call Nora** to **Call Nora on Monday** and asked the local model to save the edited card as **Nora plan** and add one copy. The first save caught an outdated revision. The model read the workspace again, saved the new text and put a copy on the other side of Fiote. I changed only that copy to **Separate plan**. [Both cards kept the right values after restart](evidence/fiote/ollama-copies.png), and each **Details** button still acted on its own label. The two live cases passed all 124 steps.

### 21 December 2026 UTC · Repeat runs on the candidate branch

Each linked check run passed all six jobs, including the compile checks. The four test columns count passes, including the explicitly selected in-tree agent tests. The two case columns give passed cases and steps. The drawing job also captures the presets, failure states, focus and controls after reopening.

| Checks | Cell | Coverage | Castle | Interface | Null | Drawing | PNGs | Optimized Linux |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| [`8605698bf`](https://github.com/lince-social/lince/actions/runs/50741582300) | 141 | 3 | 232 | 41 | 21 / 2054 | 25 / 3109 | 122 | [Passed](https://github.com/lince-social/lince/actions/runs/50748821658) |
| [`fdc5a7af4`](https://github.com/lince-social/lince/actions/runs/50749087734) | 143 | 3 | 232 | 43 | 21 / 2064 | 27 / 3342 | 131 | [Passed](https://github.com/lince-social/lince/actions/runs/50762534381) |
| [`ee1547e91`](https://github.com/lince-social/lince/actions/runs/50762599097) | 145 | 3 | 234 | 46 | 23 / 2255 | 30 / 3601 | 146 | Interface trial |
| [`523380526`](https://github.com/lince-social/lince/actions/runs/50769068618) | 147 | 3 | 236 | 46 | 25 / 2445 | 33 / 3990 | 164 | [Passed](https://github.com/lince-social/lince/actions/runs/50774346583) |

For the three desktop downloads I verified the archive digest, manifest and reported build identity. For each revision the two builds agreed on every case name and step count. In one extra local pass on `8605698bf`, the setup trial tried to send its test message before **Check** finished. The same binary passed on repeat. The case now waits for the account status. On `523380526` I downloaded the [four examples](https://github.com/lince-social/lince/actions/runs/50769068618/artifacts/17427347533) separately. The grocery list opened in a fresh library on `ee1547e91` and passed all 31 interaction and import steps. On the matching `523380526` interface all four imports passed separately (26, 30, 29 and 31 steps). That binary also passed 14 native walks in 1,303 steps. In a 146-step replay of a real model's edits, **Saved after two retries** replaced the two failure messages in the conversation. Both attempts were still available under **Show 5 steps**. The original and the edited copy kept their separate contents after restart.

The [optimized desktop for `523380526`](https://github.com/lince-social/lince/actions/runs/50774346583/artifacts/17431060747) passed all 2,445 local steps on the null host, the chat restart in 98 steps and the project import in 26. In two extra software-rendered runs during compilation, the host missed a picture in the filter and then one in the workspace. With the same `--patient` setting as Actions the five drawing cases passed all 601 steps. The two [Actions](https://github.com/lince-social/lince/actions/runs/50769068618) [reports](https://github.com/lince-social/lince/actions/runs/50774346583) matched in every case.

### 21 December 2026 UTC · Two speakers, two connection methods and a card

On [`ee1547e91`](https://github.com/lince-social/lince/actions/runs/50762599097) I used the downloaded Linux interface, isolated Cells and Ollama's local `lfm3:latest`. The 1600 × 900 drawing trials used a software renderer. A loopback relay counted the tools in model requests. No personal account, key or remote model was involved.

| Trial | Observation |
|---|---|
| Chat then build, 94 steps | Both chat requests offered zero tools. The reply remembered Orion after restart. I turned off **Chat only** in that thread, approved access, used **Details** on the new card and changed the note to **Check timeline**. |
| [Two speakers](evidence/fiote/chat-pair.png), 111 steps | I chose Design and Lince Fiote and set **Chat only** separately for each. Both gave the Tuesday review day. I restarted, opened a different thread, returned and asked for the project name. Both answered **Nova**. Four requests, zero tools. The first trial's text check missed a correct answer in a full sentence. The rerun checked the day anywhere in each reply. |
| Custom endpoint, 56 steps | I entered the same local server's OpenAI-compatible `/v1` endpoint with a blank key. The draft survived connection. The model answered **Lynx** and remembered it on relaunch. This exercised model discovery and chat through a second protocol. |
| [Travel card](evidence/fiote/travel-reopened.png), 106 steps | The model initially put spaces in two IDs. Nothing was placed until the retry used valid IDs. The workspace reported one group of five pieces. **Flight** hid only **Gate 12**, **Hotel** hid only **Room 4**. I changed Lisbon to Madrid, restarted, toggled both controls in the opposite order and verified Madrid again. |

### 21 December 2026 UTC · A card with two independent buttons

**What the provider sent.** On [`fdc5a7af4`](https://github.com/lince-social/lince/actions/runs/50749087734) I asked Ollama's `lfm3:latest` for the [travel card](30-Direction.md). I granted access in the conversation. The first edit used the words “Gate 12” and “Room 4” as the buttons' targets. The desktop rejected the edit before placing anything. The model retried with the two piece IDs and placed the five pieces together. Its answer also repeated the revision. The edit result now asks for a short explanation of how to use the controls. A model can still ignore that request.

**Testing the result.** My first check counted two text labels and missed the two button captions. I stopped that wait and replayed the actual tool calls with a fresh revision, leaving out the rejected attempt. The correct counts were 4 → 3 → 2 → 3 → 4. After editing Lisbon to Madrid and reopening, both buttons still worked. The two cases passed 106 steps. With manual save, another restart and an independent copy they passed 158 steps on each host. Loading the saved file in a clean library took a further 29 steps.

**The fix.** A new button can now link to a unique fixed label in its own group by its exact words when those words cannot be a piece ID. The [desktop tests](../../../crates/interface/src/canvas_host/desk/tests.rs) reject duplicates, partial matches, editable notes, a label in another group and a missing ID. The [scripted provider](../../../crates/interface/src/driver/provider.rs) repeats the first request and checks both returned links. The [reopen case](../../../crates/interface/cases/fiote-chat-reopen.case) adds the saved component offline. It changes just the copy to Porto and presses a different button on each card.

### 21 December 2026 UTC · Talking first and building in the same thread

**Why a switch.** On a blank desktop I connected a local Ollama model. It sometimes tried to inspect the workspace to answer a question about something I had just typed. I declined and stopped the reply. A clearer prompt improved some answers but could not reliably prevent a lookup. **Chat only** withholds the tool definitions and removes the model's access to the tools for that turn. The conversation and the Fiote's pinned instructions still reach the provider. An external agent program manages its own tools.

**A live model.** In the native interface I chose Lince Fiote and turned on **Chat only**. Ollama's `lfm3:latest` answered “Your project is called Orion.” After relaunch I asked “Which project? Reply with just the name.” [It remembered Orion.](evidence/fiote/ollama-chat.png) The local server saw zero tools on both requests. I switched **Chat only** off in Thread details and asked for the [project card](30-Direction.md). The next request offered 15 tools, including the workspace. [Fiote waited for my decision.](evidence/fiote/ollama-permission.png) After **Allow here**, the card appeared beside the conversation. I clicked **Details** twice and replaced “Call Nora” with “Check timeline”. The two cases completed all 88 steps. The model repeated an internal revision in its reply, so verified edits now include a reminder to leave it out.

**Provider setup.** **Check** now tells you what the model list established. **Send a test message** shows the model's actual answer. On an empty Ollama server the old connection page sent me to an empty list to choose a model. It now explains how to install one and retry. In a 420 × 520 Castle the server address ran across the model picker's arrow. New thread now puts the model on its own line when needed. The [chat case](../../../crates/interface/cases/fiote-chat.case) checks the switch and field heights. The [reopen case](../../../crates/interface/cases/fiote-chat-reopen.case) checks which speaker and which thread kept the choice.

### 21 December 2026 UTC · Working beside the conversation

**A small laptop.** On a 1152 × 768 output, bringing a card into view put the left edge of Settings at −72 px. The button was unreachable. **Show on canvas** now appears under the title once the current Fiote has a sketch. It pans and, if needed, zooms out just enough to keep the thread and card together. It will go no further than two ordinary zoom steps. A faraway sketch still gets a pan. Only pressing this button requests that adjustment. It neither moves the pieces nor shares a picture with a model.

On the local drawing host the left edge of Settings moved to 23.4 px. [The card and both threads fit](evidence/fiote/show-on-canvas.png). The same 106 steps passed at 1024 × 768, 1152 × 768, 1366 × 768 and 1920 × 1080. I also checked the controls in 420 × 520 and 520 × 510 Castles while sharing and after revocation. The compact, first connection and reopen sequence passed 273 steps on both the AMD driver and the software renderer.

**Another real component.** I sent this to the local model from a blank desktop.

> Make a feedback card here. Keep these four pieces together. Put two editable notes first. One should say Website and the other should say Fix the footer. Add a button labelled Details that shows and hides a label saying Due Friday.

I changed both notes and clicked Details twice. After reopening, [the card kept both edits](evidence/fiote/ollama-feedback.png) and the button still hid and revealed the deadline. All 102 steps passed. In a different run the model supplied a working toggle with a blank face. The workspace now requires text on a linked Square. It asks the model to retry the whole edit with the missing label. An unlinked shape can still be blank.

**Copying a card after a human edit.** The model attempted to save against an old revision, inspected the changed note and saved the new text. It then repeated the original group alongside the correct name in its copy request. The desktop used to reject the extra field. It now checks that group against the saved source. A replay of the model's calls, with an additional wrong-group request, passed 124 steps. It refused the stale save and the wrong group, accepted the matching group, kept both copies independent and reopened them with their different notes. The [packing case](../../../crates/interface/cases/fiote-packing.case) also checks that two identical failed writes stop the loop. A fresh request with the correct name can still add the copy.

### 21 December 2026 UTC · Returning to a long draft and keeping a packing list

**One failure on Actions.** [69fa0b3f427858106fd4584b32417c3652acbe1e](https://github.com/lince-social/lince/actions/runs/50731683683) passed Check, Cell (140), Coverage (3), Castle (231) and Interface (40). All [19 null cases](https://github.com/lince-social/lince/actions/runs/50731683683/artifacts/17409243625) passed in 1,899 steps. The [drawing run](https://github.com/lince-social/lince/actions/runs/50731683683/artifacts/17409851916) completed 2,858 steps. It passed 22 of 23 cases. At line 19 of the draft case the bottom of Message was 57.2 px below Send instead of 7 px above it. The downloaded binary passed all eight local drawing cases in 763 steps. Repeating the test under load reproduced the failure.

**Two causes.** The driver could scroll a field using its old one-line bounds after the draft had grown. That race occurred four times in twelve runs. Rechecking layout before scrolling passed 24 of 24. Manually returning from setup and Settings exposed a separate problem. The composer regained focus with the caret below the visible area. Fiote now reveals the caret when it restores focus. The [77-step regression](../../../crates/interface/cases/fiote-drafts.case) checks both a new message and a conversation.

**Fresh run.** [9a2a08ae6cc40c2adda1345f524a581b769e5262](https://github.com/lince-social/lince/actions/runs/50736915142) passed all six jobs. Check passed, Cell passed 141 tests, Coverage 3, Castle 232 and Interface 40. The [null report](https://github.com/lince-social/lince/actions/runs/50736915142/artifacts/17412431649) records 20 passes in 2,014 steps. The [drawing report](https://github.com/lince-social/lince/actions/runs/50736915142/artifacts/17412781427) records 24 passes in 3,069 steps with 120 images.

**Second build of the same revision.** The [optimized desktop](https://github.com/lince-social/lince/actions/runs/50738619640) passed both suites with identical case and step counts. I verified both downloads against their Actions digests and checked the app's build information and all files in the manifest. A local test run lost its scratch files. I changed the test setup and ran it again. The optimized app passed all 20 bundled cases, 586 drawing steps, a 98-step conversation and restart, and 26 steps importing the example into an empty library. On the debug executable one retry case timed out under local build load. It passed on its own and all nine drawing cases passed together in 878 steps with patient waits.

**With a local provider.** On a blank desktop I asked for the list again. A request for a list called Road trip resulted in a saved name and two fields with no visible title. The [revised prompt](30-Direction.md) asks for a fixed title and two editable notes. Ollama produced [all three pieces](evidence/fiote/ollama-packing.png). I edited Chargers, saved the group with **Ctrl+Shift+S** and chose **Add copy**. The manual copy started beyond the right edge at 1600 × 900. Three clicks on **Zoom out** showed both copies. I changed Passports to Tickets in just one list. Both [lists survived a restart](evidence/fiote/ollama-lists.png) with their different values. All 122 steps in the first process and 26 in the second passed on the local build.

### 21 December 2026 UTC · A second component and long messages

**From a blank workspace.** I left **To** on **Automatic**, typed the [card request](30-Direction.md) before connecting a provider and pressed Enter. I connected the local Ollama server without a key. The draft was still there. I sent it, chose **Allow here**, pressed **Details** twice and changed the note to “Call Nora on Monday”. The next request exposed two problems. The model sent old text after a human edit, then tried to add a Castle called “Nora plan copy” after saving “Nora plan”. The desktop rejected both stale data and the invented name. After inspecting again the model saved the corrected note, but repeated the failed copy request. These runs used disposable data and the same small local model described [below](#local-model).

**An independently editable list.** The first attempt at the Road trip prompt produced two shapes. The revised tool description distinguishes fixed text, editable notes and Squares. On a repeat with exactly the same words the model supplied one title and two notes. I changed the second note to “Chargers and adapters”, checked the first still said “Passports” and used **Ctrl+Shift+S** on a note to save all three items as Road trip. All 88 steps passed. The model also claimed the fixed title accepted typing. Its reply alone is poor evidence of the controls available.

**Caret and connection.** The old six-line check established the size of Instructions and the overflow hint. Ctrl+End showed that the bottom lines remained clipped. The editor now scrolls inside its own frame. The [preset checks](evidence/fiote/review.py) measure the top and bottom caret positions relative to Name as well as the fixed viewport. The [draft check](../../../crates/interface/cases/fiote-drafts.case) types eleven lines, visits both ends, adds text and erases the draft in a new and an existing thread. It passed all 58 steps locally on both the null and drawing hosts. Under load, pressing Enter immediately after opening Fiote or returning from setup could start a thread without a working model. Waiting for the account and speaker status restored the unsent draft in six consecutive first-send runs. The separate local frame and tour rerun passed 610 steps.

**Earlier builds.** The [optimized desktop trial for 4c4a972f4](https://github.com/lince-social/lince/actions/runs/50719353611/artifacts/17407987883) passed [17 conversations and 14 drawing cases](https://github.com/lince-social/lince/actions/runs/50719353611/artifacts/17407758793). [6671277ba](https://github.com/lince-social/lince/actions/runs/50724986864) passed all six push jobs. Cell passed 139 tests, Coverage 3, Castle 230 and Interface 40. The [case report](https://github.com/lince-social/lince/actions/runs/50724986864/artifacts/17408090889) records 18 passes in 1,841 steps. The [drawing report](https://github.com/lince-social/lince/actions/runs/50724986864/artifacts/17408096752) records 16 passes in 1,926 steps and 72 images. The [optimized desktop for the same revision](https://github.com/lince-social/lince/actions/runs/50730295145/artifacts/17410982789) passed [the same cases and steps](https://github.com/lince-social/lince/actions/runs/50730295145/artifacts/17410399972).

### 21 December 2026 UTC · From the store to a working thread

**Two speakers on the full desktop.** I checked the [Linux desktop from 263ff2d74](https://github.com/lince-social/lince/actions/runs/50708383044/artifacts/17401497814) against GitHub's SHA-256 and its own build information. It had UI, Instinct and Park support. In an isolated desktop I selected Design and Lince Fiote in **To**. They had separate identities on one local Ollama model. Both answered “Tuesday”. I closed Lince, reopened it, switched to Thread 1 and back, and asked for the project name without repeating it. [Both answered Nova](evidence/fiote/ollama-team.png). Four real chat requests and 94 steps across two processes passed. The test used invented data and a loopback model with cloud access disabled.

**[c33b0415f](https://github.com/lince-social/lince/actions/runs/50714501823)** passed the 17-case suite and the 14 drawing cases. Check and Interface caught a voice fixture that still passed one parent when restoring a thread. The [desktop design job](https://github.com/lince-social/lince/actions/runs/50714503626) caught it too. I supplied both parents in the test. The broader desktop run also failed in `ailuros-recovery.case` at line 281, outside Fiote.

**[4c4a972f4](https://github.com/lince-social/lince/actions/runs/50719311266)** passed all six jobs, with 139 Cell tests, 3 coverage tests, 229 Castle tests and 38 interface tests passing. [All 17 cases](https://github.com/lince-social/lince/actions/runs/50719311266/artifacts/17405836456) passed in 1,745 steps. [All 14 drawing cases](https://github.com/lince-social/lince/actions/runs/50719311266/artifacts/17405592889) passed in 1,746 steps, with 68 images. The [interface archive](https://github.com/lince-social/lince/actions/runs/50719311266/artifacts/17405503693) matched GitHub's SHA-256 and the separate case report. I ran that download on the local GPU. All seven cases and 455 steps passed, including both provider protocols with restart, both Edit panel widths and the Protein filter. I checked the card in Dark, Light, Moss and Pink.

**First connection and retry.** On a blank desktop, **chat** and **Fiote** now find the Castle in the Sand store. Pressing Enter before connecting produced a failed reply for a message that could never reach a model. The [frame case](../../../crates/interface/cases/fiote-frame.case) checks both Enter and Send, backing out and the return to an unsent draft. People can still write without an account. In a thread owned by Development Fiote, Automatic chose Lince Fiote but **Connect a provider** previously configured the owner. The [retry case](../../../crates/interface/cases/fiote-retry.case) checks the actual speaker can answer the original message after connecting. The history retains the explanation and the retry alert clears.

### 20 December 2026 · Starting on the canvas

**Why another round.** The original tour started on a Record. The desktop fixture supplied a conversation and answered its permission request internally. Neither check sent the first message from a blank canvas and pressed **Allow here** in the visible Castle. Trying that on the earlier candidate exposed three problems. Automatic required a Record, the new thread could have a blank title and a request could be waiting for a different Fiote from the one the Castle still showed.

**[51b4df0d5](https://github.com/lince-social/lince/actions/runs/50689081613)** fixed the parent of new threads, the scope of the on-screen decision and the search for nearby space. Check, coverage, Castle and interface passed. Cell passed 131 and failed one. Cases passed 11/12. The frame still expected a send with no Record to fail. The new Cell assertion also confused the saved parent with a fixed recipient. The revised checks read the actual parent from the sidebar and verify that **To** remains **Automatic**. A local rerun of the frame on that binary connected the provider from the failed message and used **Ask again**. The same message received a reply without a duplicate. An independent loopback endpoint exercised Automatic, a named Fiote, two simultaneous decisions and an existing nearby note on the downloaded binary. All four runs passed, with 97, 106, 123 and 121 steps respectively.

**What now gets tested.** The [new conversation](../../../crates/interface/cases/fiote-workspace.case) starts with an empty canvas. A [loopback endpoint](../../../crates/interface/src/driver/provider.rs) issues ordinary tool calls and checks the desktop's responses. After approval it creates a heading, an editable note, a Square and a detail. The next turn reads the person's changed note before saving the four pieces together and putting a copy on the canvas. Each Square controls its own detail. The [restart](../../../crates/interface/cases/fiote-workspace-reopen.case) runs in a separate process with the endpoint offline. It reopens the two independently edited notes, checks the saved model, adds a third copy from **Custom Castles** and presses the new button twice. The interface archive includes the same four-piece file as `project-plan.castle`. Only that file is taken from the test workspace.

**[54487973d](https://github.com/lince-social/lince/actions/runs/50692176480)** passed all six jobs. The [case report](https://github.com/lince-social/lince/actions/runs/50692176480/artifacts/17393104395) and the local run agreed on 14/14 cases and 1,400 steps. The first version of the restart case exercised both cards but stopped before adding a third from the library.

**What the first pictures missed.** Five tool transcripts appeared as five extra conversations. Reopening a thread while approval was pending could leave “Working…” on a completed step because the new subscription restarted its revision counter. The thread list now follows actual conversations and the adapter carries revisions through a switch. Only a pending request uses the strip. Active grants and sketch sharing are under **Workspace access**. The last revocation returns focus to **Message**. A two-minute unanswered request expired locally without leaving a decision or a new placement.

**Checking the actual text.** In Comfy Pink the project heading, button and detail initially painted zero text pixels. The controls still worked. Moss cropped the same text. New short pieces now reserve space for a line and its border. The [drawing checks](evidence/fiote/review.py) look for both containment and painted glyphs on each of the three labels, before and after copying. The narrow thread title now clips inside its column and leaves the menu clear.

**Who needs me?** The first pictures still said “Design is working…” alongside a request for permission. With two requests the composer said both were working. Both statements persisted for the full 30-second checks. The activity line now leaves off anyone awaiting a decision on this computer. Other speakers and the individual **Stop** choices stay available. The sidebar marks both faces and names the first queued request, matching the one above the composer.

**[3d7b1fc83](https://github.com/lince-social/lince/actions/runs/50696818393)** passed all six jobs. The [case report](https://github.com/lince-social/lince/actions/runs/50696818393/artifacts/17396186394) has 14 passes in 1,426 steps. The [drawing report and 44 pictures](https://github.com/lince-social/lince/actions/runs/50696818393/artifacts/17395264012) have nine passes in 1,198 steps. After a restart without the provider, the person added a third copy through **Custom Castles**, edited it and used its own button.

### 20 December 2026 · Switching accounts

**Two servers with the same models.** I connected two independent loopback servers to one Fiote. The first account disappeared from the picker as soon as the second listed its models. One saved result per Fiote meant the last check won. Checks now belong to the saved connection and include the account identity. A test message keeps the discovered models. Inspecting or selecting an account leaves its check time alone. A connection moved to a new server starts without the former server's catalog.

**Where the messages went.** The editor now detects an account change even when the model ID stays the same. It checks both against the stored settings before saying **Saved**. In a local 129-step test I switched Design from Blue to Green, both offering `careful-2`. Blue received the next message in the existing thread. Green received the first message of the new thread. After a process restart the servers received the next two messages in the expected order, Green and then Blue.

**Two routes on one server.** The [account case](../../../crates/interface/cases/fiote-accounts.case) uses the same host, port and model ID on two paths. The server reports the actual path of each request. The case also checks an account that another Fiote saved and nobody currently uses. Previously **Check** reported that no one had saved it. Settings now finds the saved connection independently of the open conversation.

**[cb1ec0453](https://github.com/lince-social/lince/actions/runs/50701144044)** passed the [15 conversations and 1,550 steps](https://github.com/lince-social/lince/actions/runs/50701144044/artifacts/17396627670) and [11 drawing cases and 1,472 steps](https://github.com/lince-social/lince/actions/runs/50701144044/artifacts/17397347407). The 53 pictures include provider setup, the answer to a test message and the saved model. Locally the same 11 drawing cases passed. One **To → Automatic** press was lost in the local back-navigation case. Three immediate repeats passed.

<a id="local-model"></a>

### 21 December 2026 UTC · Trying a local model

**An actual request.** In a disposable desktop I connected a local Ollama server over loopback with cloud access disabled and used `lfm3:latest` (1.7B, Q4_K_M). I gave Design instructions to inspect before editing, use native notes and linked Squares, and keep replies short. I sent the [project card request](30-Direction.md) and chose **Allow here**. The server supplied the tool calls. The test forwarded the native Ollama requests and replies unchanged. No personal account or existing workspace was involved.

**What the person can use.** The model supplied an editable note, a Square targeting a text piece and the Friday detail. It omitted the positions and the group on each piece. Previously the canvas spread out items that the saved scene still placed at the same point. Lince now lays out a new unpositioned batch in reading order and assigns a group when none was specified. In this run the three centres were 72 units above, 28 below and 100 below the chosen origin. [The result](evidence/fiote/ollama-card.png), [after pressing Details](evidence/fiote/ollama-hidden.png) and [after reopening the detail and editing the note](evidence/fiote/ollama-edited.png) are actual frames from that run. All 89 steps passed in about five minutes. The small model included internal identifiers in its reply. Its choice of pieces, wording and speed are model-dependent.

**The thread after a restart.** I connected the server directly and used **Automatic** without a starting Record. The first reply was “Friday”. On relaunch the sidebar and conversation returned, but the editable title was blank. The title subscription had followed Development Fiote, still selected in Settings. The placement now saves the thread's parent independently of both Settings and the default Record for a new thread. With this fix the title and messages returned. I switched to Thread 1 and back, then asked for the project name without repeating it. [The answer was Orion](evidence/fiote/ollama-reopened.png). Both processes passed all 54 steps.

**A repeatable check.** The [native protocol case](../../../crates/interface/cases/fiote-ollama.case) uses a scripted server with `/api/tags` and streamed `/api/chat`. It checks a keyless connection, a test message and the inline decision before any edit. On the first 1280 × 720 run the toggle extended 76 px past the screen. **Show on canvas** brought it into view. The newer 1152 × 768 test also requires Settings and the thread list to remain accessible. The [next process](../../../crates/interface/cases/fiote-ollama-reopen.case) checks the saved title, both threads and the edited card offline.

**[263ff2d74](https://github.com/lince-social/lince/actions/runs/50708382119)** passed [15 cases and 1,595 steps](https://github.com/lince-social/lince/actions/runs/50708382119/artifacts/17400621565) and [12 drawing cases and 1,572 steps](https://github.com/lince-social/lince/actions/runs/50708382119/artifacts/17401095851). The 55 pictures include the reply to a stream that stayed active for over two minutes. The [download](https://github.com/lince-social/lince/actions/runs/50708382119/artifacts/17400119420) matched GitHub's SHA-256 and its case report matched the separate report byte for byte. This run predates the two scripted Ollama cases and the title and camera fixes above.

### 20 December 2026 · Earlier F4 verification

**Build and reports.** Started from `d6fe5f866f12f26395b915022791760b72fdf0df` on main ([baseline](https://github.com/lince-social/lince/actions/runs/50670960637)). The baseline passed the five build and test jobs. The JSON report showed 7 of 11 cases passing. Cases failed at Record selection in steps, back and tour, and the dependent reopen failed. The revised paths wait for the matching Record to settle and use Enter to open it. The [first review binary](https://github.com/lince-social/lince/actions/runs/50673492615) at `457eb4340` passed check, Cell and coverage. Its `fiote-cases.json` passed 12/12 cases and 1,149 steps. Castle exposed a faulty revocation fixture, interface exposed an unpumped inspection and cases failed during picture capture. The Ubuntu runner's llvmpipe lacked `VK_KHR_external_fence_fd` and exportable SYNC_FD fences. That round used the null suite on Actions and drew on hardware. Intermediate pushes on the same branch supersede earlier runs.

**[Candidate ab202a1ed](https://github.com/lince-social/lince/actions/runs/50678160471)** · `ab202a1ed2ef0a3249f0c8d20795d453a123fc45` · [Linux debug binary](https://github.com/lince-social/lince/actions/runs/50678160471/artifacts/17388495722) · [JSON report](https://github.com/lince-social/lince/actions/runs/50678160471/artifacts/17387922570). Artifacts expire 27 December at 21:15 UTC. The report and the local Nix build agree on 12/12 cases, 1,165 steps, zero failures. Request 28, frame 56, settings 94, quiet 91, Protein 39, history 62, few steps 74 and reopen 12, back 67, keys 86, Sand 46, tour 510. The drawing tour adds four steps for the two override pictures. For a ready Fiote, **Settings → Fiotes → Change model → model choice → Save changes** shows Saved. Selecting Fiotes explicitly now opens its roster even after a prior visit to another Fiote. Reopening Design confirms the choice and the unsent message survives.

| Candidate job | Observed result |
|---|---|
| Check | Passed both builds with warnings denied |
| Cell | 129 passed, 10 ignored, including the three mock agent fixtures run separately |
| Coverage | 3 passed |
| Castle | 224 passed, 5 ignored. Includes both Fiote ledger tests and the two-peer test. The ACP command selected zero tests in this run |
| Interface | 35 passed, 1 ignored. Four private-button inventory tests also passed |
| Cases | 12 passed. No skipped steps or stopped cases |

The peer fixture keeps the owner's visibility rule while withdrawing the reader's grant. Removing the final rule would have restored general visibility. Only the authorized reader saw the content-free writing signal. The other peer could neither join nor receive an update. Revocation cleared the reader's cursor while the writer was still active.

**[Test harness rerun](https://github.com/lince-social/lince/actions/runs/50683019281)** · `21637c82f4f4bc629125ae3e68a33e8a1e098146` · [Linux binary](https://github.com/lince-social/lince/actions/runs/50683019281/artifacts/17389089674) · [JSON report](https://github.com/lince-social/lince/actions/runs/50683019281/artifacts/17389344125). These artifacts expire 27 December at 21:59 UTC. Only the test script and drawing fixture generator changed. Enabling the test-agent feature actually ran all three ACP tests for expiry and private URLs, exactly one answer and Stop during permission. The Cell job also built the mock agent and separately ran three of the ten ignored tests. Check passed, Cell passed 132, coverage passed 3, Castle passed 227, interface passed 35 plus four inventory checks, and cases again passed 12/12 with 1,165 steps. The two Rust test totals for Cell and Castle include the new tests. Use the earlier candidate for the exact binary reviewed on the GPU.

**Drawing host.** Arch Linux, AMD Radeon Graphics (RADV RENOIR), Mesa 26.3.1-arch1.3. The downloaded binaries ran unchanged. The `ab202a1ed` artifact matched GitHub's SHA-256 digest and its bundled JSON matched the separate report byte for byte. The GPU review used the first review binary and the candidate after the Ubuntu software Vulkan failure. The candidate passed 17 headless cases and 2,160 steps. The 114 PNGs comprise 52 original views, 16 Instructions states, 32 activity views, six compact and wide views, two override views, two Fiote filter views and four Protein Area captures. Initial Castle 880 × 660, compact 520 × 510, wide 1200 × 722, Sand 420 × 520. The local reports and captures are under `target/fiote-stage/ci-{fields,tour,motion,looks}` with adjacent JSON files.

**Activity.** In Dark, Light, Pink and Moss, a single sidebar face changed 18, 18, 18 and 19 times in two seconds, within the ten per second ceiling. Pixel differences stayed inside 28 × 27, 28 × 27, 28 × 24 and 28 × 27 px respectively. Long titles now stay clear of the second line and timestamp. Reduced motion kept the ring stationary in all presets while text streamed. Each idle sample after retry, while hidden and after Stop measured zero frames, run requests and progress reports. Wait for Stop to disappear after retry before sampling, since the final text can arrive ahead of turn completion.

**How to repeat the pictures.** Use the latest tested run in [results](#results) and its matching checkout. The [extra cases](evidence/fiote/review.py) reuse the tour, the walks and the project card. Generate them inside the same scratch subshell before its closing parenthesis. Run these alongside the 52 standard pictures. Inspect the trees and compare the pixels of each pair of sidebar captures.

```bash
review=$(mktemp -d)
trap 'rm -rf -- "$review"' EXIT
python3 institute/trails/design/evidence/fiote/review.py "$review"
"$bin" drive --host headless --pictures "$out/pictures" \
  "$review"/*.case crates/interface/cases/protein-filter.case > "$out/review.json"
```

**Measurements.** Dimensions are in logical pixels. The mounted test changes the preset without closing New thread. The walks read the actual control boxes, including Voice, and the face tests compare foreground and background colours.

| Check | Dark | Light | Comfy Pink | Moss |
|---|---:|---:|---:|---:|
| D12 · Instructions inner height with six / seven lines | 124 / 124 | 124 / 124 | 134 / 134 | 125 / 125 |
| M5 · Search, To, In, Message, Name and pickers | 34 | 34 | 42 | 38 |
| Combo gap from 8, scaled once | 8 | 8 | 10 | 9 |
| Shared 12 px marker after font scaling | 12 | 12 | 12.75 | 12 |
| D5 · Check microphone / Download height, minimum 30 | 30 / 30 | 30 / 30 | 33 / 33 | 30 / 30 |
| D7 · Placeholder to page contrast | 8.31 | 6.09 | 3.66 | 6.04 |
| D7 · Typed to placeholder contrast | 2.15 | 2.94 | 2.42 | 1.94 |

- **D12.** The clipped field hid real overflow. Measuring wrapped paragraphs fixed this, then a rerun found the detached hint still had accessible bounds. The label now exists only during overflow. Equal character counts of narrow and wide text exercise different wrapping. The hint is absent for narrow text and exactly six explicit lines, painted for wide text and seven lines in every theme.
- **M5, combo and marker.** Initially Pink Search, In, To and Message measured 41, 38, 34 and 40. Moss measured 38, 35, 34 and 37. Rebuild layouts from unscaled values and follow the active theme in mounted fields, including the Boards composer. Both pickers now share their marker. **D5** measured 30 px for the import buttons in all themes. Hidden zero-sized controls are excluded. **D7** uses the same placeholder mix throughout. Pink has the lowest page contrast.
- **D6, E1–E5.** In Advanced and Thread details the last button row leaves the normal section gap. Repair text lines up with the text column. Disabled rows say “Off · Needs a provider”. The empty conversation offers one connection action and the explanation that people can still talk. The menu masks the text beneath it. The overflow entry “37 more not installed ›” was in Advanced on this installation, aligned with the list at x = 8, 8, 12 and 10 respectively.
- **Item 25 and the original save report.** The tour checks the model in the editor, Saved, reopening, a thread-only change to Scripted Brisk and the reset in `thread-override` and `thread-reverted`. After the reset the next reply uses Scripted Careful. The [loopback test](../../../crates/interface/src/driver/provider.rs) reopens the Host twice and compares stored endpoint and model with the following request. The rejected ID fails on use and `careful-2` succeeds. A late Check stays with its account. The owner's particular model and provider remain unverified. The Protein case selects Review rules, clears, selects again and restores Any Protein. The open and selected pictures check glyphs as well as semantic values.
- **Conversations and authority.** The previous strip missed requests from other participants. Thread inspection now collects pending requests across actors, including mentions, and binds the reply to the requesting Fiote. Mixed permission and private question fixtures, stale choices, wrong actor, wrong thread, Stop and operator-only controls are covered by the agent, ACP and mounted interface tests. The lesson now seeds its proposed change and preserves it across reopen without an account. The request ledger and private-button inventory run with the workflow. Three normally ignored Cell tests passed locally with the repository's synthetic ACP agent. They cover login and conversation, answering a question and cancelling on Stop, and reopening after an inherited directory change.
- **Workspace.** The [scripted provider](../../../crates/interface/src/canvas_host/desk/tests.rs) uses the ordinary thread and `lince_workspace`. One Allow here covers the initial inspection, two notes, a linked sketch, save, instantiation and a second turn. Pumping the Content thread during inspection fixed the fixture timeout. Another thread and a write after Revoke access are refused. Journal reopen verifies six pieces in total and two independent groups, each with its own local target. Separate tests cover interruption of dispatched work, moving a piece, preserving a human edit, replay and targeted undo. Those checks use the workspace operations directly.

**Owner handoff.** Use the [tested desktop and card](#results) for [stage B](30-Direction.md#doit) in a chosen workspace, then run the [Organ pilot](Design.md#pilot). The local model and scripted accounts cannot establish entitlement, paid service behavior or the cause of the original save problem on the owner's machine. Live voice needs separate credentials, models or recordings. Leave the assigned Geist journey and physical Park testing with their respective owners. M10 remains accepted and N25 remains outside Fiote.

## Design specification and regression reference

**Two boundaries.** This redesign is for Fiote. Other Sands and Castles keep their look and behavior, so leave the shared [look](../../../crates/controls/src/look.rs) and [Boards kit](../../../crates/boards/src/kit.rs) defaults alone and put Fiote's parts in its own crate. The conversation and composer are shared with the Record Castle. Improvements there reach both, and the Record Castle keeps its own thread tabs. The second boundary is authority. Controls marked `geist-authority` can only be pressed by a person, never by an agent driving the interface. Carry that mark to every new control for accounts, keys, settings, recipients, permissions, private answers, tokens and microphones.

<a id="wrong"></a>

## Original symptoms before the redesign

The owner typed `gpt-6.3-astra` in Manage Fiote, could not find Save, returned to the roster and saw the old model. Treat that string as reported input. Availability depends on the account. Do not hard-code it or assume that a provider rejected it. The exact failure in the owner's binary remains unverified.

| Path in the baseline | What to reproduce |
|---|---|
| Manage Fiote → Profile and connection → Provider and model | Type into Model. Provider URL, Authentication method, Account, Reasoning effort and API key separate the edit from **Save provider settings**. Back does not submit. Other Save controls apply to different fields. Provider buttons can submit immediately. |
| Manage Fiote → Connections → selected native profile → Check | When a catalog is returned, **Use model · …** sends Configure immediately, resets reasoning and fast mode and updates the context budget. Check what survives reopening. **Test response** is a separate inference request. |
| Change settings during a run or while disabled | A running Fiote can reject configuration. The disabled branch can preserve the old configuration while changing only the enabled flag. Check the actual error or stored value before drawing conclusions from a success indicator. |
| Return from management | The roster can lose the visible subject. The connected label follows profile selection. The user cannot tell which account was checked, which change was stored or whether inference works. |

**Historical baseline at `86d697998`.** Use these observations to check regression coverage in the redesigned controls. The old routes and causes below refer to that revision.

| Cause | Effect | Box |
|---|---|---|
| `configure_inner` in [Cell Fiote](../../../crates/cell/src/fiote.rs) returns success for a disabled Fiote after storing only the off switch. | A new model, account or key is dropped and the interface reports no error. | F1 |
| `remember_connection_configuration` in [profiles](../../../crates/cell/src/fiote/profiles.rs) clears the selected connection when the Fiote is disabled. | Turning a Fiote off and on forgets its connection. | F1 |
| Saving the selected connection answers “Disconnect this connection before editing the active profile.” | The connection you use is the one you cannot edit. | F1 |
| Provider, Enabled and Fast buttons in the former profile editor (`session/management.rs`) send the stored settings. | A typed model stays in the field, looks applied and was never sent. | F1 |
| Every new status rebuilds the open settings page, and choosing another Fiote clears all drafts, both in [session](../../../crates/fiote-castle/src/session.rs). | Work elsewhere can take the caret out of a field. Switching discards edits without asking. | F1 |
| Connections are stored per Fiote while [credentials](../../../crates/fiote/src/credentials.rs) are shared by provider, method, endpoint and account. | A second Fiote has to be connected again to an account that is already signed in. | F1 |
| The command list offers `/lock`, two error messages recommend it, and only `/login` is handled by the [composer](../../../crates/boards/src/threads/composer.rs). | No handler for `/lock` was found. It appears to be sent to the conversation as an ordinary message. | F2 |
| Every Record has a Fiote button that opens the Castle on that Record. **Prepare conversation** there runs `prepare_inner` in [behavior](../../../crates/cell/src/fiote/behavior.rs). | A grocery list can become a Fiote that starts assigned work by itself. | F2 |
| A thread accepts one Fiote, one run and one `@Fiote`. Session, summary, context, instructions and usage files are named after the thread only. | Two Fiotes would overwrite each other. A mention already discards the thread's saved agent session. | F3 |

The Connections page also draws one wide button for each sign-in method of every provider the model library knows. Assistant stacks a request, its attachments, a microphone, wake recordings, a voice and three local models in one column. Compare the earlier [roster](frames/fiote-castle.png), [management](frames/fiote-manage.png) and [empty request](frames/fiote-empty.png) captures with a fresh run. They document prior symptoms. T3 Chat's public [interface feedback](https://feedback.t3.chat/p/uiaccessibility-inconsistent-click-handlers) and [picker request](https://feedback.t3.chat/p/better-model-picker) informed the separation of history, account settings and searchable choices. The desired session discovery is a product goal. Verify actual provider support locally.

<a id="settled"></a>

## Settled choices

Earlier drafts left these open. Build them this way. Raise a conflict with the owner before choosing differently.

| Question | Answer |
|---|---|
| Where do recipients live? | On the composer, directly above the text they apply to. The header keeps the title and the source. |
| What happened to the Assistant request? | It is New thread with **Automatic** in To. Lince picks the Fiote through the existing request route, with its receipts and retry protection. The separate form goes away. |
| Who owns an account? | This computer. Every local Fiote can use it. A Fiote stores which account and model it prefers, a thread stores what it started with. |
| When does a saved setting apply? | Model, thinking, speed and instructions: to new threads. An open thread keeps what it started with until someone changes it in Thread details. Account repairs, the folder and On or Off: from the next reply everywhere. A reply being written finishes as it started, and saving is never refused because something is running. The page says which of these applies, beside the field. |
| Does turning a Fiote off change its settings? | No. Off stops it from answering. Everything else can still be edited and saved. |
| What saves as I type? | Text that belongs to a Record: the Fiote's name and instructions, a thread's title. It shows the ordinary Record save state. Every other setting waits for **Save changes**. |
| When is a thread created? | With its first message. Opening New thread and leaving creates nothing and keeps the draft. |
| What is a new thread called? | The start of the first message, cut at a word. Renaming is permanent. No model is called to name it. |
| How do I tell people from Fiotes? | By their [faces](#faces). A face is a picture, else two initials, else two characters of a hash of the id. People are circles and Fiotes rounded squares. |
| What moves? | Only someone working right now: the arc around a working Fiote and the dots of a person writing. What waits for you is still and filled. Reduced motion stops both, and the words stay. |
| Can Fiotes talk to each other? | Yes. A Fiote that mentions another in its reply gets an answer in the same thread, at most four such replies per human message, and the sidebar says “Design and Research are talking · 2 of 4”. Delegated work opens a side thread shown under its parent. |
| What does Automatic do in a thread? | When nobody else answers a message, the Lince hierarchy picks one Fiote, which answers in the same thread. |
| Can others see what I have read? | No. What you have read is yours alone and only decides New reply and Needs you. Others can see that you are writing, and you can turn that off. |
| What if I send while a Fiote is writing? | The message is posted at once and says “Waits for Design”. When that reply ends, Design answers everything waiting in one reply. Other Fiotes and people are unaffected. |
| What does Stop do? | It ends that Fiote's reply and clears what was waiting for it. Messages and completed edits stay. **Ask again** is on the message. |
| How do I change the model of an existing thread? | … → Thread details. It applies from the next reply, in that thread only. |
| What replaces `/lock`? | **Stop everything**, in Advanced and as `/stop-all`. It stops replies and waiting work, closes agent sessions and outside access. Accounts stay signed in, and the button says so. |
| What does a Record's Fiote button do? | Open New thread with that Record as the source and your last eligible recipients. The Record stays an ordinary Record. |

<a id="pages"></a>

## Pages

One frame holds every page. A 240 px sidebar on the left, one page on the right, one scroll area in each. Opening Settings changes what is in both columns and never adds a row of tabs. The top of the sidebar then reads **← Redesigning Organ** and returns to the same thread, draft and scroll position. Sketches specify hierarchy, order and wording. They do not specify borders.

| Page | The question it answers | Reached from |
|---|---|---|
| [Conversation](#p-chat) | What was said, what is happening, what do I say next? | Opening Fiote, any thread row |
| [New thread](#p-new) | Where does this belong and who answers? | **+**, a Record, `@` in an empty Fiote |
| [Thread details](#p-details) | What does this thread know, use and cost? | … in the header |
| [Providers](#p-providers) | Which accounts work here, with which models? | Settings, any “Connect” or “Sign in again” |
| [Fiotes](#p-fiotes) | Who is this collaborator and what may it do? | Settings, a Fiote's name in a message |
| [Threads](#p-defaults) | What is filled in for me, and what do others see of me? | Settings |
| [Voice](#p-voice) | Which microphone, which voice, when does it listen? | Settings, the microphone |
| [Permissions](#p-permissions) | What can be touched right now, and how do I take it back? | Settings, the access mark in a thread |
| [Advanced](#p-advanced) | What do I need once a year? | Settings |
| [Compact Sand](#p-sand) | The same conversation beside the work | … → Place on canvas, Store |

<a id="p-chat"></a>

### Conversation

```text
Search                     +  │ [De][Re]+ Redesigning Organ                    …
                              │ Design · Lince tools · Organ Castle, can edit
Needs you                     │
[Re]?     Transfer review     │ You                                        10:42
          Research asks you   │ Where does adding a contact get confusing?
                              │
Pinned                        │ [De] Design                                10:42
[De]◌(Ga) Redesigning Organ   │ The first place I had to guess was the page
          Design is working   │ name. I left two notes beside the Castle.
(Ga)…     Finance             │ Added 2 notes · 6 steps                     Undo
          Gabriel is writing… │
                              │   Edit the group “Organ header”?
Recent                        │   Only this group, until you revoke it.
[Fi]      Morning routine     │                          Decline   Allow here
          Habits              │
Settings                      │ +  Message…                                    ↑
```

`[  ]` is a Fiote and `(  )` a person, overlapping in the build. `◌` turns while a Fiote works, `…` steps while a person writes, `?` waits for you.

**Sidebar.** Search and New thread on one line. **Needs you** appears only when something waits for you: a mention, a question, a permission, a failed reply. Then Pinned, then Recent by last activity. A row starts with the [faces](#faces) of who is in the thread, then the title and time, then one line: what is happening now in words, or the source Record when nothing is. The faces carry the [activity](#activity), so a glance down the list shows what moves, what is still and what waits for you. Hover or focus shows the last message. The row's accessible name says all of it in words. Focusing Search opens the filters: Record, Protein, participant, this workspace, and **Group by Record**. An active filter stays visible as one removable line with its count, “Open work · 4 threads ×”. The list never reorders under the pointer. Settings stays at the bottom.

**Header.** Up to three faces beside the editable title show who will answer. Press the faces or **+** to change **To**. Hover or focus for names, including anyone mentioned in this draft. Under the title, the source Record opens that Record. The native speaker’s access label opens Thread details. **Lince tools** means the speaker can work with Lince data and still needs a project folder for terminal access. If this thread has workspace access, its scope follows and opens a small popover with **Show on canvas** when there is a sketch, **Share sketch view**, what is shared and **Revoke access**. At the right, **…** holds Rename, Pin, Open task, Call, Place on canvas, Thread details and Delete thread. When a call is live, one line appears here with who is in it and Join.

**Transcript.** Text runs at most 720 px wide, however wide the Castle is. The author's face, name and time appear when the author changes. Your own messages have no face. While a person writes here, their face and moving dots sit below the last message with “Gabriel is writing…”. A reply that is not next to its question quotes the first words of it. Everything a Fiote did becomes one line at the end of its reply, “Added 2 notes · 6 steps”, with Undo where undo is possible. Opening it shows the plan, each step, its output and diff. A proposal reads “Proposed” and has Review. An applied change reads as what happened. **Copy** stays visible. Drag over one or more paragraphs and press Ctrl+C to copy the selection. Click text and press Ctrl+C, or use **Copy**, to copy the full Markdown. Edit and Delete appear on hover and keyboard focus. **Copy code** copies only the snippet, with indentation intact. When there are several snippets, the buttons are numbered in reading order. Ctrl+C in an editor still copies the selected text. Other actions include Reply, Edit, Read aloud and Delete. New text keeps the view at the end only if it was there. Otherwise **New reply ↓** waits at the bottom.

**The one place that asks.** Permissions, private questions, sign-in requests, changed instructions and a recovered voice request all use the same strip above the composer. It says who is asking, for what, and what will happen. One at a time, most urgent first, with “1 of 2” when there are more. Nothing else in the conversation interrupts.

**Composer.** The message field grows between **+** and Send in a single row. Pending files stay visible above the row after the picker closes. Each file shows its name, type, size and **Remove**. Text files can also be converted to a snapshot in the draft. While a Fiote writes, Stop sits beside Send, because you can keep writing. With several replies, Stop opens the list of names and **Stop all**. **+** holds three groups. Attach files, Paste image, Record or link. Steps, Question. Dictate, Voice conversation, Commands, Send as plain text. Typing `@` or `/` is the fast route to the same lists. The microphone moves next to Send once a speech model or endpoint works.

| Moment | What the page shows |
|---|---|
| No account yet | The portrait, “Connect a provider to talk with Fiote” and **Connect a provider**. Below it, “You can write to people without one”. The composer works. |
| No threads yet | New thread itself, ready to type. |
| A search or filter finds nothing | “No threads in Open work” and **Clear filter**. Never the first-use message. |
| A reply fails | In its place: “Research couldn't answer. Its sign-in expired.” with **Sign in again** and **Ask again**. Other replies stay. |
| The source is gone or access was revoked | The thread stays readable if access allows. One line says what is missing. Sending is unavailable and says why. |
| Offline | Messages wait with “Sending…”. The draft is never lost. |

<a id="p-new"></a>

### New thread

```text
                          │ New thread
                          │ In   Design                                    ▾
                          │
                          │ Design       Model A        ▾     Chat only  ○
                          │ Research     Model B        ▾     Chat only  ●
                          │
                          │ To  Design, Research
                          │ +  Message…                                    ↑
```

The caret is in the message. Everything above is already filled in, so the whole path is **+ → type → Enter**. **In** is the Record you came from. Without one it is the Fiote's own threads, and a thread with only people asks for a Record.

Each Fiote chosen in **To** has its own model picker. On a narrow screen the picker goes below the name. Thinking appears for models that offer it. For a model account, switch **Chat only** on to ask a question without offering tools to that speaker. New threads start with the switch off, even if you keep the last model. People have no model controls. Choosing a different model opens the same [model picker](#parts) used everywhere, affects this thread only and offers “Use for Design from now on”.

**Automatic** is the first entry in To and shows “Lince picks who answers” in place of model lines. A Fiote that cannot answer is marked here, before sending, with its repair. If a default recipient lacks access to this Record, leave it out and say so.

<a id="p-details"></a>

### Thread details

A page with five short sections. Each shows its current answer and opens for the rest.

1. **Who answers.** Each Fiote with its model, thinking and speed in this thread. For a model account, **Chat only** withholds tools from that Fiote's next replies. The same switch appears in New thread when you choose the speaker in **To**. It stays with this speaker and thread across restarts. **Use Fiote's settings again** restores model settings and keeps the tool choice. Agent programs manage their own tools and list the options they offer.
2. **Folders.** A native Fiote can use a project just in this thread. **Choose project folder** starts with **Allow commands**, which enables file edits and a shell running as the user, including access outside the folder. Choose **Read files** or **Edit files** to restrict access. Changes take effect on the next reply. **Use Fiote folder** returns to the shared default. Browse and Remove change that default across threads. Lince permissions are separate. Chat only disables all project tools. With a folder, native replies read up to 32 KiB of its root AGENTS.md and report when it is truncated.
3. **Instructions.** What this thread started with, ancestor first, and the context sent. If they changed since, **Use the new instructions**, available when no reply is running.
4. **Use.** Context used of its limit, tokens per reply, cost when reported. “Not reported” when it is unknown. Private to this account.
5. **Outside access.** Open a connection for another app, copy it, copy its private token, close it. Closing revokes the token.

**Long native turns.** The model can continue through tool calls and context summaries until it returns a final answer, you press Stop, or a guard stops the turn. An active HTTP stream has no elapsed-time deadline. A five-minute gap between reads ends a stalled connection. Tool commands have their own timeout. Each new turn can use up to 128 regular model requests, 256 requests including context operations, and 512 tool calls. Before another request, the runtime checks for one million reported input and output tokens across the turn. A completed request can exceed that threshold. Missing usage still counts toward the request limit. These limits constrain repeated calls and cannot guarantee a currency ceiling. A new message starts a fresh budget. External agent programs control their own model requests.

**Reply length and timing.** Fiote sends the selected reasoning effort when configured on the ChatGPT route. It leaves temperature and the output token limit unset there. Temperature affects sampling. The model can finish a response or request tools, and the harness decides whether to call it again. The GenAI adapter requests up to 4,096 output tokens per call. For a long build, the command tool accepts a timeout of up to six hours and defaults to two minutes. Stopping a turn ends its remaining work. A fresh message can continue from the conversation history.

**Looking up tools.** Call `lince_describe` with `{}` for permitted Lince action names. If the schemas exceed the tool preview limit, keep the list of names in the model's view. Ask for one action by its exact name to see its schema. Project tools such as `run_command` are separate tools. Call them directly when the current thread offers them.

<a id="p-providers"></a>

### Providers

```text
← Redesigning Organ       │ Providers                                    Add
                          │
Providers                 │ ChatGPT                      Signed in
Fiotes                    │ x…@example.org · used by Design, Research      ›
Threads                   │
Voice                     │ Service B                    Sign in again
Permissions               │ used by Fiote-3                                ›
Advanced                  │
                          │ Found on this computer
                          │ Local model service                       Use it
```

**The list.** Each row shows the account's local name, safe hint, [state](#states) and who uses it. Matching masked addresses get short distinguishing tags. A signed-out ChatGPT row offers **Sign in again**. Repair stays on that row, with **Open again**, **Copy link** and **Cancel** on the page. Adding an existing identity points back to its saved account.

**Discovery.** Sign-in fetches the account's models. Opening a model picker refreshes missing lists and those at least 15 minutes old. **Refresh models** asks again on demand. Searching filters the current lists by model name, identifier and account. A failed refresh marks the last good list stale. A successful empty list clears it. **Add model ID** keeps a manually entered ID separate and unverified until the provider lists it. Model names and thinking levels come from the account.

**Add** opens **Connect a provider**. Found on this computer comes first, with **Use it**. Then **Continue with ChatGPT**, which opens the browser. Then one searchable field for every service that takes a key. The key field masks what you type. A blank key keeps the form open without saving an account. **More ways** holds a custom endpoint, another agent program and an outside app. Choosing one asks only for what that one needs. While the browser is open: “Finish in your browser”, Open again, Copy link, Cancel. It notices completion by itself. Connecting from an empty Fiote saves the account, picks a usable model for that Fiote, says which, and returns to the waiting message.

**One account** shows, in this order:

1. Its state, when it was last checked, and **Check**. A check never sends a message.
2. **Models.** A search field, favorites first, then the account's own list by human name, with the identifier in secondary ink. Each says what is known: works with the workspace, thinking levels, speed, context. Star it, or set it as the default for new Fiotes. If the list cannot be read, keep the current choice and offer Try again and **Type an identifier**.
3. **Send a test message.** States that it uses the account. Shows the answer or the reason.
4. Sign in again, Log out, Remove. Each names the Fiotes and threads affected before it acts.
5. **Advanced.** Endpoint, sign-in method, account identifier. For an agent program: executable, arguments, environment, folder, session data.

<a id="p-fiotes"></a>

### Fiotes

The list shows each Fiote's face, name and state, with its children indented under their parent. Add asks for a name. Search appears past ten. Opening one gives a single page:

```text
                          │ ← Fiotes
                          │ Design                                      On ◉
                          │ Ready
                          │
                          │ Name            Design
                          │ Instructions    You look at interfaces with …
                          │                 Saves as you type
                          │ Inherits from   Lince Fiote                    ▾
                          │
                          │ Model           Model A · ChatGPT              ▾
                          │ Thinking        Automatic  ▾    Speed  Normal  ▾
                          │ Used by new threads. Current threads keep theirs.
                          │
                          │ Folder          lince · from Lince Fiote  Change
                          │ Can run commands there as you.
                          │
                          │ Assigned work   Starts by itself               ◉
                          │ 2 in progress, 1 waiting                       ›
                          │ Advanced                                       ›
                          │
                          │ Unsaved: Model           Cancel   Save changes
```

- **Who it is.** Picture, name, instructions, what it inherits from. The picture is an image, the lynx in its colors, or its initials. **All instructions** shows the full text a new thread will receive, ancestor first, and any error in it.
- **What it uses.** Account and model in one picker, thinking and speed only if the model offers them. Keep the current thinking level when the new model supports it. Otherwise say “Thinking is now Automatic” before saving.
- **What it may touch.** The folder and where that setting comes from. State plainly that commands run with your own permissions and the folder is not a fence.
- **What it is doing.** One list for assigned work, activations and delegated work, newest first. Each row has its state, what started it and Open thread. Stop while it runs, Retry when it failed. **Run now** and **Stop all its work** sit above the list.
- **Advanced.** Context limit in KiB with its allowed range, technical identifiers, and **Delete**. If it cannot be deleted, the reason is there before you press: it is the last one, it has children, or it is running.

A new Fiote starts assigned work by itself, as today, and this page is where that is visible and can be turned off. Existing ones keep their setting.

<a id="p-defaults"></a>

### Threads

**New threads.** Three choices. **Include:** who I last wrote to here, a fixed list, or nobody. **Model:** each Fiote's own, or the last one I chose. **When I choose Automatic:** let the Lince hierarchy route it, or use a local model to decide. The second reveals that model's [download row](#parts). These fill in New thread. Open threads never change.

**What others see.** **Show others when I'm writing**, on by default. Motion follows Reduce motion in Appearance and in Fiote appearance. There is no separate switch.

<a id="p-voice"></a>

### Voice

1. **Devices.** Microphone, Speaker, and a three-second test that shows the level.
2. **Dictation.** On this computer or a saved endpoint. The chosen model has one download row. An endpoint shows its address, model, key and **Allow cloud transcription**, because audio leaves the computer.
3. **Hey Fiote.** Recorded examples, 0 of 3, with Record, Save and Discard. Import, check or clear a reference. Choose how it listens: addressed requests, the phrase, or the local speech check.
4. **Spoken replies.** Read replies aloud, mute, and the English voice with its download row.

Listening starts from **+ → Voice conversation** and never from this page. Today the mounted Assistant page owns the voice session, so leaving it ends the session. Give it to the Fiote placement and the thread it was started in, so opening Settings does not cut a sentence. While any microphone is open, the conversation shows one line saying what it listens for, with **Stop**. Closing the Castle closes the microphone. A request that was heard and not sent goes to the asking strip with Add to message, Copy and Discard. If delivery is uncertain, say so and link the original before offering to send it again. Leaving with unsaved examples says they will be discarded.

<a id="p-permissions"></a>

### Permissions

Only what is true now. A row per live permission: who, in which thread, on what, what it allows, and **Revoke**. Shared views, folders and open connections for other apps use the same row. Empty reads “No Fiote can touch anything right now.” Granting happens in the conversation, where the reason is. This page is for taking back.

One closed section is the exception. **Allow one voice action** replaces One-time voice permissions. It lets a program that drives the interface do a single named thing once, such as one microphone check. Keep its eleven actions, its expiry and its cancellation when anything relevant changes.

<a id="p-advanced"></a>

### Advanced

**Stop everything**. The list of known agent programs and Update it. Messages from optional provider adapters. A link to Fiote appearance, which stays in Configuration. Licenses and credits, one row each. Nothing here is needed for a normal conversation.

<a id="p-sand"></a>

### Compact Sand

```text
[De]+ Redesigning Organ                       ⤢  …
Design · Commands enabled
Design                                        10:42
The first place I had to guess was the page name.

+  Message…                                        ↑
```

The same conversation bound to one thread, 420 × 520 at first, usable down to 320 × 280. No sidebar and no second title. **⤢** opens the Castle on this thread with the draft and the caret where they were. The asking strip, Stop, call line and **+** work as in the Castle. Placed from the Store without a thread, it shows New thread. At the smallest size the secondary line and time go first. The last lines of text, the message field, Stop and a pending permission never do.

### Width

| Castle width | What changes |
|---|---|
| 1100 px and up | Sidebar 240. Text stops at 720. The rest is margin. |
| 680–1099, including 880 × 660 | Sidebar 240, resizable from 200 to 320. Width is remembered per placement. |
| Below 680 | The sidebar becomes a drawer from a button beside the title. It covers, takes focus and closes with Escape. |
| Below 420 | Caption above its value on settings pages. Buttons keep their words. |

<a id="parts"></a>

## Parts

Build each of these once in the Fiote crate and compose every page from them. If a page needs something that is not here, the page is probably wrong.

| Part | What it guarantees |
|---|---|
| **Row** | A face or face stack, title, one secondary line, at most one button. 44 px high with two lines, 32 with one. The whole row is the target. Used for threads, accounts, Fiotes, work, permissions, models. |
| **Setting line** | Caption, value, then reason or unit under the value. Captions share one 112 px column. One visible caption and one accessible name. [33](Design.md#g33) |
| **Save bar** | Appears at the bottom of the page when something is unsaved, names what changed, stays in view while the page scrolls. Cancel, then Save changes. Becomes “Saved” only after the stored values were read back. |
| **Picker** | One popover for models, recipients, Records and Fiotes. Opens at its control, caret in its search, current choice marked, arrows and Enter, Escape returns focus. The model picker shows favorites, then the account's list. |
| **Asking strip** | Who, what, consequence, two buttons. Used only above the composer. |
| **Download row** | A local model's name, size, state and one of Download, Import, Cancel or Check. Used for dictation, voice and routing. |
| **Section** | A 16 px title and space. No box and no line around it. Closed sections show their current answer. |
| **Empty state** | One sentence and one button. |
| **Face** | One participant: picture, else initials, else hash characters. Circle for a person, rounded square for a Fiote. Carries at most one activity mark. See [faces](#faces). |
| **Face stack** | Up to three faces overlapping from the left, then “+N”. Each face keeps a 2 px ring in the surface behind it, so overlaps stay readable. One accessible name for the stack. |

**Look.** One quiet surface. Sizes 20 for the page title, 16 for messages and fields, 14 for actions and rows, 13 for secondary text. Space 4 inside a pair, 8 between peers, 16 between groups, 24 between sections. Pressable things are at least 30 px high. Edges belong to fields, popovers and the single main button. Rows and secondary buttons have none until hover or focus. Accent marks three things: the selected row with a slim bar at its left edge, keyboard focus, and the main button. Never fill a row with accent behind text. The [measured pairs](Design.md#g43) show why. These are starting values. Adjust them once, in the parts.

**Color and type come from the theme.** No literal colors. Today `MUTED` is the same as Ink, so derive Fiote's secondary ink and hairline by mixing Ink into Surface and measure at least 4.5 to 1 for secondary text in all four presets. Keep the `fiote.*` style kind, so per-Sand overrides reach the new Sand too. Respect text size, spacing and roundness settings.

**Icons.** Reuse Plus, Search, Pin, Back, Close, Check, Stop, Copy, Pencil, Delete and Info. Add More, Send, Sidebar, Attach and Microphone to the shared set. Icon-only is allowed for **+**, Send, Stop in the Sand, …, ⤢ and the drawer. Each has a name and a tooltip. Everything else is a word.

**Character.** The lynx keeps its portrait, colors and motion preferences. It appears in the empty state, on a Fiote's page, and as a Fiote's face when chosen. It never fills the space of the conversation.

**Stillness.** At rest nothing moves. Motion means someone is working right now, and only two things move: the [working arc and the writing dots](#activity), within their budget. A status change updates its own row and never rebuilds the page, the field being typed in or the list. Long lists build only visible rows. A closed or hidden Fiote asks for nothing.

**Words.** Verbs on buttons, the same verb for the same act everywhere. No identifiers, revisions, URLs or JSON outside Advanced and copied text. New captions go through the language catalog. Check Portuguese widths.

<a id="states"></a>

### One vocabulary for state

| Subject | Words | Next step shown |
|---|---|---|
| Account | Found here | Use it |
| | Finish in your browser | Cancel |
| | Signed in, or Key saved, or No key needed | None |
| | Sign in again | Sign in again |
| | Signed in, plan not available | Sign in again |
| | Not reachable | Check |
| | Answered a test, 10:40 | None. Only a real answer earns these words. |
| Fiote | Ready · Working · Off · Needs a provider | Turn on, or Connect |
| Thread | At rest · Working · Writing · Waiting · Needs you · New reply · Stopped, as in [activity](#activity) | Open |
| Message | Sending… · Not sent, with the reason · Waits for Design | Cancel, or your text back in the field |
| Setting | Unsaved · Saving… · Saved · Not saved, with the reason | Save changes, or Try again |

Finding a program, listing models, signing in and receiving an answer are four different facts. Show the one that was established. Keep the existing sentences for private message delivery.

<a id="faces"></a>

### Faces

Everyone in a conversation has a face. Nothing in today's threads draws one. Published social profiles already carry an `avatar` picture, and Fiote has its lynx portrait and colors. Build on both.

| Question | Answer |
|---|---|
| Which picture? | A person: the avatar of their published profile, where you may see it. A Fiote: the picture chosen on its page, an image or the lynx in its colors. Pictures come from media you already hold, never from an outside address at draw time. One that fails to load falls back without a broken-image mark. |
| No picture? | Two initials: the first letters of the first two words of the name, or the first two letters of a one-word name. Gabriel Souza is GS, Design is De. Letters of any script count. Punctuation, digits and emoji do not. |
| No usable name? | The first two characters of the uppercase hexadecimal SHA-256 of the id. The same id gives the same two characters on every device. |
| Which background? | For initials, one of six tints derived from the theme and chosen by the same hash. Measure each for 4.5 to 1 with its initials in all four presets. A Fiote with its own colors uses them. |
| Person or Fiote? | Circle for a person, rounded square for a Fiote, so the difference survives without color. |
| Sizes | 20 px in To and pickers, 24 in sidebar rows, 28 beside a message author, 48 on a Fiote's page. |
| Who is in a row's stack? | Everyone who wrote in the thread or receives it by default, and anyone writing or working there now. Not you, unless you are alone. Order: whoever needs you, then whoever works or writes, then the latest author. |

<a id="activity"></a>

### Activity at a glance

Each face carries its own state. The row's words name the most urgent: Needs you, then Working or Writing, then New reply.

| State | When | The face | The row says | Ends when |
|---|---|---|---|---|
| At rest | Nothing is happening and nothing is new | Plain, with a ring in the surface color | The source Record | Something happens |
| Working | A Fiote writes a reply or runs a step here | Comes to the front. An accent arc turns around it, one turn every 1.6 s | “Design is working” | The reply ends or stops |
| Writing | A person types in this thread's message field | Comes to the front. Three dots at its lower right light in turn | “Gabriel is writing…” | 5 s after their last key, on send, or when the field loses focus |
| Waiting | A message waits for a busy Fiote or for a free run | Accent ring, still | “Waits for Design” | Its run starts |
| Needs you | You were mentioned, asked a question or for permission, or a reply you started failed | Comes first, with a filled badge: @, ? or ! | “Research asks you”, title in bold | You read the mention, answer, or retry or dismiss the failure |
| New reply | Something arrived since you last read | Plain | Title in bold | You open the thread |
| Stopped | Someone pressed Stop or the run was interrupted | Plain | “Stopped · 10:42” | The next activity |

**Motion budget.** Only the working arc and the writing dots move. They draw at most ten times a second and redraw only the face's square. They stop when the row scrolls away, the sidebar closes, or the Castle is hidden or off every screen. At most eight faces move at once. Beyond that the ring stays still. With reduced motion in Appearance or in Fiote appearance nothing moves: the arc becomes a still filled quarter and the dots stand. Words and badges never depend on motion or color alone.

**What it needs underneath.**

- **The thread list query** returns, per row, its participants with names, kinds and picture references, and its activity. It never loads messages. A change updates one keyed row.
- **What you have read** is kept per thread and per person. It syncs only between your own devices and is shown to nobody. It decides New reply and when a mention stops needing you. Nothing records this today.
- **Writing** reuses Record presence. Today it carries cursors for the title and body of a Record being edited, only to sessions that may read it, with a 20 s lease and at most 64 documents per session. Add a writing signal for a thread's message field. It carries no text and is sent at most every 3 s, only to sessions that may read the thread. A Fiote's streaming is Working, not Writing. The sidebar asks only for its visible rows, so check that limit. **Show others when I'm writing** in [Threads](#p-defaults) turns it off.
- **Working, waiting and failed** come from the Cell's runs, keyed by thread and Fiote after F3. Questions and permissions come from the asking strip's sources.

<a id="ledger"></a>

## Where everything goes

Every control in the baseline, so that nothing disappears by accident. Mark each line when the new home works. If you find a control that is missing here, add it before removing it.

| Today | New home |
|---|---|
| **Castle header and roster** · Manage Fiote, Back to conversations | Settings, and **←** with the thread's title |
| Fiote buttons with state and model, Previous, Next | Settings → Fiotes, one scrolling list. State without the model. |
| Prepare conversation | Happens with the first message to a Fiote. Never turns another Record into one. |
| Portrait and last reply bubble | Portrait in the empty state and Fiote page. The reply is in its thread. |
| Fiote colors, published profile avatars | [Faces](#faces) in rows, messages, To and pickers |
| Refresh, Refresh activations, Check browser login | Gone. The page follows its source. Check stays on an account. |
| **Profile and connection** · Name, System prompt | Fiote page |
| Provider buttons, Model, Reasoning effort, Fast mode | Model, Thinking and Speed on the Fiote page, New thread, Thread details |
| Chat only | New thread → choose a Fiote in **To**, or Thread details → Who answers. **To** marks each speaker with tools off. |
| Provider URL, Authentication method, Account | Account → Advanced |
| API key, Connection credential | Connect a provider, and **Replace key** on the account. Empty keeps the saved key. |
| Enabled | On switch beside the Fiote's name |
| Retained context bytes, Save context limit | Fiote → Advanced |
| Browser login: start, open, copy, cancel | Connect a provider, and Sign in again |
| Working directory, override, use parent's, clear | Fiote page → Folder |
| **Runs and assigned work** · delegated, activations, assigned, their threads | Fiote page → one work list |
| Run now, Stop current and pending runs, Stop child, Stop task, Retry | Same list |
| Assigned work starts automatically | Fiote page → Assigned work |
| **Parent and instructions** · parent, effective, pinned | Fiote page, and Thread details → Instructions |
| Refresh thread instructions, Apply current instructions | Thread details → Use the new instructions. The asking strip when they changed. |
| Reset session, Reset conversation choices | Thread details → Use Fiote's settings again |
| **Manage roster** · Ask Fiote, choose, create, delete | Automatic in To. Fiotes list. Fiote → Advanced → Delete. |
| **Agent** · executable, arguments, environment, folders, metadata, options | Account → Advanced for that agent program |
| Check, Discover, Load options, Reset choices to defaults | Account → Check. Options load when the page opens. Agent defaults stay a choice in each option. |
| Sign-in methods, link, private login terminal, cancel, log out | Account, with the terminal shown in place while signing in |
| Agent permission options, Dismiss | Asking strip |
| Load conversation choices, pending choices, session options, directories | Thread details |
| Image, audio and file support | Shown where it matters: the matching item in **+** is unavailable with the reason |
| **Connections** · saved profiles, Connect, Edit, Remove, Log out, Disconnect | Accounts. Disconnecting one Fiote is choosing another account, or none, on its page. |
| Check, Test response, models, thinking, fast | Account → Models and Send a test message |
| Add agent, Add model API, Add external host, Discover, installation steps | Add → Connect a provider → More ways |
| Refresh registry, provider diagnostics | Advanced |
| **Questions** · form, requested page, copy link, submit, decline, cancel | Asking strip, and Needs you in the sidebar. One without a thread opens from there. |
| **Assistant** · request, reference, files, recipient, send | New thread with Automatic, or a named Fiote |
| Request state, reply, Stop, Open conversation, Inspect last request | The thread itself. Its receipt shows as message state. |
| Configure recipient | The Fiote's name, then its page |
| **Audio** · devices, test, wake examples, references, listening modes | Voice. Starting and stopping in the conversation. |
| End voice conversation, recover or copy an unsent request | The listening line, and the asking strip |
| Automatic replies, mute, English voice | Voice → Spoken replies |
| One-time voice permissions | Permissions → Allow one voice action |
| Read last reply, Stop speaking | Read aloud on any message, Stop in the same place |
| Destination routing and its three local models | Settings → Threads |
| **Conversation settings** · state, usage, tools, MCP connection, private token | Thread details |
| Audio call, Video call, Share screen, Join, Group, members, invitation, call history | … → Call, which opens all of it. A live call has its own line. |
| Open thread Record, Open task Record | … menu. The source is under the title. |
| Thread title, create, delete with its question | Title in place, **+**, … → Delete thread |
| Workspace: Allow here per match, hover to locate, Decline | Asking strip, with the same highlight on the canvas |
| Workspace: Share sketch view, Stop sharing, Revoke | The access mark under the title, and Permissions |
| **Message tools** · files, image, reference, steps, question, dictation, commands, literal text | **+**, with attached items above the text, each removable |
| `/login`, `/lock`, agent commands | `/connect` with `/login` still accepted, `/stop-all`, the agent's own commands |
| Dictation settings | Voice → Dictation |
| Edit, delete, plan, steps, tool output and diff, deleting a transcript, private delivery review | The message, as today, closed until asked |
| Attachments: preview, play, save, convert to text | On the attachment itself, in the message or above the text |
| Open originating conversation on a custom component | Still opens the thread |
| Fiote appearance, colors, motion | Configuration, linked from Advanced |
| Licenses and credits | Advanced |

<a id="f1"></a>

## F1 · Make setup reliable and discoverable

Pages: [Providers](#p-providers), [Fiotes](#p-fiotes). Parts: Row, Setting line, Save bar, Picker. Verify them in the same frame as F2.

- [ ] **One entry point.** Put Providers in Settings. A new user sees **Connect a provider** at the point of need. A returning user with a valid connection lands in the conversation. Keep the same Fiote, thread, draft and return focus through setup, cancellation and reauthentication. Route the saved `fiote.open` setting, `/login` and every sign-in error to this destination. The [lesson](../Lince.lingua) still says “AI connections”. Keep that phrase findable and ask the owner before changing the Record.
- [ ] **Recognize what is available.** Inventory existing browser sign-in, credential slots, discovery, local services and external agent routes. Offer **Use it** for supported reusable sessions, with a safe account hint and explicit choice. Distinguish detecting a launcher from authenticating an account. No credential scraping, secret copying or automatic account switching. Provide browser sign-in, appropriate API key entry and a custom endpoint path where supported. Explain unsupported reuse and the shortest fallback.
- [ ] **One list of accounts for this computer.** Build it from the saved connections of every Fiote and the shared credentials, joined by provider, method, endpoint and account. Keep each Fiote's effective choice. Credentials stay local and out of every synced Record. Merge nothing whose endpoint or account differs.
- [ ] **Make the account list truthful.** One aligned row per account with a [state](#states) and one next action. Connect authenticates, Check refreshes availability, the test message explicitly sends a sample, Sign in again repairs, Remove explains affected threads. A catalog result alone proves no entitlement to inference or tools. Keep logout distinct from choosing another account.
- [ ] **Discover models.** Use the selected account's catalog. Search human names and identifiers, favorite models and choose a default. Indicate workspace capability, availability, reasoning choices and context limits when known. Today's catalog carries no tool capability per model, so say “not known” until a source exists. Handle empty, stale, offline and unsupported catalogs. Offer manual IDs and technical fields under Advanced. Preserve an existing custom choice when discovery fails. Discard late results for a different account.
- [ ] **One edit, one outcome.** Keep one draft per Fiote or account and the [Save bar](#parts) while it is dirty. Changing a field or provider stages the change. On Back, or when opening another Fiote, offer Save, Discard or Keep editing. Show validation beside the field and retain rejected input. Never echo secrets. An empty key preserves the existing credential for that account. Explain incompatible setting changes before commit. A status update never moves the caret or replaces typed text.
- [ ] **Save whatever the Fiote is doing.** Store every field of a disabled Fiote and keep its connection. Accept changes during a run and apply them as [settled](#settled). Until F2 stores a thread's own choice, a saved model reaches every thread of that Fiote from its next reply, and the page must say that instead. Allow editing the account in use. Enabling without a working account saves and then shows what is missing.
- [ ] **Verify persistence.** Reconcile the Fiote configuration and selected account, handling a partial write explicitly. Read the committed values back before showing Saved. Guard against duplicate submissions, stale refreshes and switching Fiotes mid-request. Preserve unrelated configuration and existing sessions. Scope user defaults to future choices and keep existing thread selections stable.

**Exit check.** With a fake ChatGPT account, discover two choices, pick the second without typing an ID, save, leave, reopen, restart and inspect the next new thread's outgoing request. Use the same account from a second Fiote without signing in. Repeat with a refused save, an expired session, disabled Fiote, active run and interrupted profile update. Type in a field while another Fiote finishes a reply. No false confirmation, silent loss or surprise test call. A first-time user can find their way from an empty Fiote to a tool-capable conversation.

<a id="f2"></a>

## F2 · Put threads first in the Castle and Sand

Pages: [Conversation](#p-chat), [New thread](#p-new), [Thread details](#p-details), [Compact Sand](#p-sand), and the rest of Settings.

- [ ] **History.** Build the [sidebar](#p-chat). Pins are personal, durable and distinct from recipient routing. Show the source Record even when pinned, open it directly and return to the same thread. Resolve duplicate titles by identity. Preserve ordering on reopen. Handle empty results, revoked access and a missing source. Use existing thread identities and access boundaries. The list needs its own light query of title, source, last activity and marks. Loading messages to draw it is a failure.
- [ ] **Faces and activity.** Build [faces](#faces) and the [activity states](#activity) for the sidebar, the author line and To. Store what each person has read. Add the writing signal to Record presence with its access check. Keep the moving marks within their budget.
- [ ] **New thread.** Build [the page](#p-new). Carry the source when opened from a Record. Otherwise show where the thread will belong. Let the user accept the last eligible defaults and immediately type and send. Create the thread with the first message and name it from that message. Recheck access before sending. Never silently reuse a recipient from an unrelated private context. Store the chosen account, model, thinking and speed with the thread. F2 can begin with one Fiote. Complete the multi-select in F3.
- [ ] **Conversation.** Build [the page](#p-chat). Retain drafts, attachments, mentions, requests, delivery state, history and scroll position through thread changes. Keep sender, message and reply relationships clear. Keep the composer available. Keep proposed and applied actions distinguishable. No model badge, permanent management tabs or diagnostic strip in chat.
- [ ] **The asking strip.** Move workspace access, agent permissions, private questions and recovered voice requests into it. Keep their existing scope, expiry and authority checks. Answering one never answers the next. A question that changed while you were reading it is replaced visibly and cannot be answered as the old one.
- [ ] **Automatic.** Send it through the existing [request entry](../../../crates/cell/src/fiote/entry.rs) with its request identity, receipt, recovery and routing choice. A retry after an uncertain delivery inspects the first request before sending another. Then open the resulting thread like any other.
- [ ] **Settings.** Build the remaining [pages](#pages). Work through the [ledger](#ledger) before removing an old control. Preserve scoped Record entry points, keyboard commands and direct links.
- [ ] **Compact Sand.** Use the same conversation and state for a thread-bound placement. Verify how the existing embedded thread surface is placed. Add a thin placement if needed. Expansion, collapse and reopen preserve identity, draft and running turn. Two views of one thread share one draft. They must never cause two sends.
- [ ] **Keyboard.** Every action works without a pointer. Tab goes sidebar, header, transcript, strip, composer. Arrows move in a list, Enter opens, Escape closes the topmost layer and returns focus to what opened it. A strip that appears is announced and never takes the caret. Enter sends, Shift+Enter breaks the line. Add shortcuts for Search and New thread only while focus is inside Fiote and only on free keys.
- [ ] **Visual pass.** Compose from the [parts](#parts). Check the [widths](#pages), text baselines, hit targets, long names, large text and the four theme presets. Keep the active subject, typing area, permissions and Stop reachable at narrow widths. No accidental wrapping, clipped menus, competing cards or oversized blank panels.

**Exit check.** Start from a Record, find and pin a thread, filter by Protein, switch views, open the source, return, resize to a compact placement, expand and resume. Reopen Settings and return with unsent text intact. Open New thread and leave: no thread exists. Press Fiote on an ordinary Record: the Record is unchanged. Verify keyboard-only operation, long names, narrow geometry and empty history. With a scripted Fiote working in one thread, a fake peer writing in a second, a mention in a third and a question in a fourth, each row shows its state before it is opened. Reduced motion shows the same with nothing moving. A participant without picture or name keeps the same two characters after a restart. The normal path is New thread → type → Enter.

<a id="f3"></a>

## F3 · Make one conversation work with several participants

```text
To                                   Search people and Fiotes
  Design       Always          ▾     ×
  Research     Always          ▾     ×      Sign in again
  Fiote-3      When mentioned  ▾     ×
  Gabriel      Always          ▾     ×
Only for your messages. Others here choose their own.
```

- [ ] **Separate identities.** Provider accounts own credentials. A Fiote owns its identity, instructions, capabilities and authority. A Record supplies the source context. A thread owns its history. Persist stable participant IDs and per-thread choices separately from the Fiote's global settings. Keep private account references local. Never replicate credentials in a shared Record. A missing provider is repaired in Providers without silently substituting another model.
- [ ] **No legacy paths.** Nobody depends on old Fiote data, so nothing migrates and no old fallback stays (owner, 12-17). A thread's stored recipients are the only routing: a seeded or new Fiote thread stores its Fiote, and a thread without recipients answers nobody unless mentioned. Ordinary Record conversations get no implicit recipients. Verify that changing an account default or creating a second thread leaves the first thread's effective model alone.
- [ ] **Addressing.** The To popover edits the sender's standing recipients for this thread. Support zero, one or several Fiotes and ordinary users. Choose **Always** or **When mentioned**. The line above the message shows who the next message will address without making the sender retag regular participants, “To Design, Research, Fiote-3 this time”. With nobody who answers automatically it says “No Fiote will answer”. Keep other readers and their defaults unchanged. Adding a recipient grants no access. Require a separate explicit sharing decision for someone outside the audience.
- [ ] **Resolve once per human send.** Combine defaults with explicit mentions, deduplicate by stable identity and snapshot the result for that message. Preserve linked, quoted and code-aware mention behavior. Disambiguate names before sending. Surface unavailable or unauthorized targets. Persist the message once and start one eligible run per addressed Fiote. Use ordinary delivery and notification rules for humans. Check what an ordinary Record message notifies today, and build no second system here. Prevent remote or generated messages, retries and forwarded work from triggering unintended runs. Preserve explicit delegation, task and Laboratory routing.
- [ ] **Isolate each run.** Audit every thread-only assumption in the Cell, transport and UI. Start with the running map, open tool connections, the native tool lane and the `turn`, `summary`, `context`, `instructions`, `agent-session`, `agent-options` and `usage` files. Key them by thread and Fiote. A mention keeps every participant's saved session. Track the initiating message, participant and run identity through streaming, tools, context, usage, errors, history, cancellation and retries. Keep replies attributed and tied to their parent even when they arrive out of order.
- [ ] **Stop, wait and ask again.** Stop one reply, stop all for that thread, ask again for just the failed participant. Implement [waiting](#settled) with the coalescing that activations already use. The limit of eight concurrent runs makes a ninth wait with the same words. Reject late updates to cancelled or superseded runs.
- [ ] **Protect the workspace.** Bind tools to the individual Fiote, thread, workspace and actual access grant. One agent cannot inherit another's approval. Recheck target and revision before writes. On conflict preserve the human edit and let the other participant inspect the current state before retrying. Keep undo selective. A pending approval must identify the actor and consequence. Stop and revocation must remain reachable during streaming.

### Routing examples for a prepared local fixture

Use Design and Research as default Fiotes, Gabriel as an authorized human default and Fiote-3 as mention-only. Each row represents one user message. Keep other authorized readers' normal access intact.

| Send | Expected result |
|---|---|
| “Review this” | Design and Research each respond once. Gabriel is addressed once. |
| “@Fiote-3 check navigation” | The same defaults plus one Fiote-3 reply. The next untagged turn returns to the defaults. |
| “@Design @Design ask @Research” | Two runs total. Gabriel is addressed once. |
| Clear defaults and send plain text | One ordinary message. No Fiote starts. |
| With defaults empty, mention two Fiotes | Both respond once. A quoted code sample containing a handle triggers nobody. |
| Design responds mentioning Research | Research answers once in the same thread. At most four Fiote-to-Fiote replies follow one human message, the same pair at most twice in a row. Stop ends the chain. |
| Retry Research after its provider fails | Only Research retries. The original user message, successful replies and human notifications stay single. |
| Two more messages while Design writes and Research is done | Both are posted at once. Research answers each turn as it is free. Design answers both in one following reply. |
| Stop Design with a message waiting | Design's reply ends and nothing follows by itself. Research continues. **Ask again** starts one run. |

**Exit check.** Use the same Fiote in two threads with different models. In one thread run two Fiotes concurrently, fail one, cancel and retry independently, switch threads and reopen. Assert the actual model, instructions, context, tools, access and reply identity per request. Exercise a conflicting edit on one Sand and a revoked participant. A human-only thread must still work without an AI account.

<a id="f4"></a>

## F4 · Prove the complete experience

| Evidence to leave | Pass condition |
|---|---|
| [ ] Provider and persistence tests | F1 exit check, fresh sign-in, existing account, unsupported discovery, catalog failure, rejected ID, account switching during Check and restart. One regression per row of [what is wrong](#wrong). Read back durable values independently of the widget. |
| [ ] Coding rehearsal | In disposable copies of Lince and a second project, give Fiote and Codex the same read-only investigation and a small approved change. Check root instructions, chosen account, model and folder, permission changes, command status, diff, test result and the untouched neighboring thread. Reopen and verify both choices. Record any difference before claiming parity. |
| [ ] Native Castle and Sand cases | F2 exit check plus managed selection, back navigation, keyboard focus, pending question, approval, Stop and recovery. Update old navigation selectors while preserving the original assertions. Exercise the prepared learning link without a live call. |
| [ ] Thread and Cell tests | F3 matrix plus ordinary human delivery, duplicate names, remote trigger refusal, per-recipient cancellation, stale events, retry idempotence and two reopen cycles. |
| [ ] Nothing left behind | Every line of the [ledger](#ledger) is checked in the running Castle. A test lists every [Fiote request](../../../crates/fiote/src/config.rs), connection request and voice operation with the control that sends it, or the reason none does. Adding one without a home fails. |
| [ ] Quiet at rest | An idle thread without workspace access, at 880 × 660, exposes only Search, New thread, the visible rows, Settings, title, source, …, To, the message field, **+** and Send. Any other control fails the case. An idle or hidden Fiote requests no frames and no status. |
| [ ] Activity at a glance | While one Fiote works, only its face's square redraws, at most ten times a second. With nothing working or writing, or with the Castle hidden, no frames. Faces, badges and rings are captured in all four presets, with and without reduced motion. A writing signal never reaches a session that cannot read the thread. |
| [ ] Few steps | Continue a thread: 0 clicks. New thread: 1. Change a Fiote's model from a conversation: at most 5, ending in Saved. Revoke access from its thread: 2. |
| [ ] Person-only controls | The [existing authority test](../../../crates/interface/src/geist/coverage_tests/voice_tests.rs) and the inventory check in `.github/scripts` cover the new controls. Update both in the change that moves them. |
| [ ] Native visual review | Capture the baseline and revised controls at the Castle's initial 880 × 660, a compact placement and a wide layout. Include every [page](#pages), setup, error, new thread, active conversation and open menu. Check actual glyphs, contrast in the supported presets, hit regions, focus order, edge placement and scrolling. Verify the Protein filter opens with legible choices and accepts selection. |
| [ ] Workspace rehearsal | Use a scripted tool-capable provider in a disposable workspace. Ask from an ordinary thread for two notes and a neighboring editable sketch. Interrupt, move a piece, revise, save and instantiate a copy. Preserve the original, the user's edit and unrelated items. No Laboratory detour or manual ID entry. |

A run reports every failure it finds and does not stop at the first. Run what Linux Actions can cover first and keep the captures that need this machine for one pass at the end.

Record evidence and unrun checks here. Update [the field guide](30-Direction.md) with the actual shipped navigation. Keep the real signed-in trial separate from simulated evidence. The owner can then run [stage B acceptance](Design.md#acceptance) in their chosen workspace, followed by the [Organ pilot](Design.md#pilot). A live account or physical Park session is unnecessary for the automated work. Leave the separately assigned [Geist verification](Design.md#deferred-geist) in its existing place.

<a id="evidence"></a>

### Historical evidence · 18 December 2026

The [Fiote workflow](../../../.github/workflows/fiote.yml) runs [six jobs](../../../.github/test-fiote.sh). These are recorded results from the former `fiote-cell` branch.

- **Cycle 5 · [50330707917](https://github.com/lince-social/lince/actions/runs/50330707917) · `ab956c72c`.** Five jobs green. Ten of eleven cases passed. Clear filter intermittently left “0 threads” in `fiote_history`. The scripted tour passed. Four GPU walks passed. Picture review reported zero blockers, one visible issue and nine minor issues. M10 was accepted.
- **Cycle 6 · [50337414436](https://github.com/lince-social/lince/actions/runs/50337414436) · `09f53812b`.** All six jobs passed including the history fix in `sidebar.rs`. The [F4 results](#results) cover the nine subsequent picture checks. The merge into main was `7c1e8680c`.
- **Provider and persistence.** [Cell tests](../../../crates/cell/src/fiote/tests.rs) for an account checked without a model, an endpoint with no model list, a second Fiote using a signed-in account, a disabled Fiote keeping every typed setting, display names kept from a model list, refusals without the engine prefix. Restart: [fiote-steps-reopen](../../../crates/interface/cases/fiote-steps-reopen.case).
- **Castle and Sand cases.** Eleven [native cases](../../../crates/interface/cases/) named `fiote-*`, all passing: frame, settings, steps and reopen, back, keys, history, sand, request, quiet, and the [tour](../../../crates/interface/cases/fiote-tour.case) — 446 steps over every part of this plan with a scripted local provider (two models, a failing reply, a slow one, a reply that mentions another Fiote).
- **Threads and Cell.** [Thread tests](../../../crates/cell/src/fiote/tests/threads.rs): stored recipients, a mention without recipients, Fiote-to-Fiote replies limited per message, side threads, waiting and per-Fiote Stop, a failed participant asked again alone, the ninth run waiting, list order, Protein and workspace filters, the change counter for threads the Cell makes.
- **Nothing left behind.** [castle_ledger](../../../crates/fiote/tests/castle_ledger.rs) maps every request to its control.
- **Quiet at rest.** [fiote-quiet](../../../crates/interface/cases/fiote-quiet.case) at 880 × 660; idle runs request no frames (`idle` steps in the tour and quiet cases).
- **Visual review.** [Four presets](evidence/fiote/) walked with 13 snapshots each on this machine's GPU from the Actions binary, reviewed through cycle 5; contrast pairs for faces, rows and hover in every preset are a [unit test](../../../crates/fiote-castle/src/session/faces.rs).

Not run here: the signed-in trial with a real account; faces moving within their redraw budget and reduced motion, which need a session that draws; a peer's writing signal; the asking strip; the workspace rehearsal; and a Park session. Stage B acceptance and the Organ pilot are the owner's.

<a id="code"></a>

## Code map for the implementing agent

| Start here | Trace |
|---|---|
| [Turn loop](../../../crates/fiote/src/runtime.rs), [wording and regressions](../../../crates/fiote/src/runtime/wording.rs), [literal requests](../../../crates/fiote/src/runtime/wording/request.rs), [workspace tool](../../../crates/cell/src/fiote/workspace_tool.rs), [desktop edits](../../../crates/interface/src/canvas_host/desk/edits.rs) | Follow the user request, recent sketch, current inspection, exact placement and target, verified readback, retries and final message. |
| [MCP settings](../../../crates/fiote-castle/src/session/settings/mcp.rs), [pairings and export](../../../crates/cell/src/fiote/pairings.rs), [private directory](../../../crates/utils/src/instance.rs), [bridge](../../../crates/transport/src/mcp/paired.rs), [tool permissions](../../../crates/transport/src/native/paired.rs), [pairing checks](../../../crates/cell/src/fiote/tests/calls_and_pairings.rs) | Trace the client’s environment, connection, grant revision and Record scope. Check [Command readings](../../../crates/engine/tests/command_queries.rs) separately from historical samples. |
| [Call controls](../../../crates/media-components/src/calls/fiotes.rs), [media adapter](../../../crates/interface/src/adapter/media/calls/agents.rs), [Cell call](../../../crates/cell/src/fiote/call.rs), [provider transport](../../../crates/fiote/src/communication/call.rs), [speech](../../../crates/fiote/src/communication/speech.rs), [handoffs](../../../crates/cell/src/fiote/handoff.rs) | Trace consent, allowed sources, wake and context, output channels, cancellation and relay limits. |
| [Workflow](../../../.github/workflows/fiote.yml), [release](../../../.github/workflows/build.yml), [driver provider](../../../crates/interface/src/driver/provider.rs), [extra case generator](evidence/fiote/review.py), [report checker](evidence/fiote/verify.py), [status reader](evidence/fiote/attempt.py) | Match artifact names, reproduce a failure, distinguish a scripted refusal from a regression and check status freshness. |
| [Panel](../../../crates/fiote-castle/src/session.rs), [sidebar](../../../crates/fiote-castle/src/session/sidebar.rs), [new thread](../../../crates/fiote-castle/src/session/new_thread.rs), [conversation](../../../crates/fiote-castle/src/session/conversation.rs), [details](../../../crates/fiote-castle/src/session/details.rs) | Combo layout, account state, filters, recipient choices, Stop and thread overrides. |
| [Settings](../../../crates/fiote-castle/src/session/settings/), [provider UI](../../../crates/fiote-castle/src/session/settings/providers.rs), [Fiote editor](../../../crates/fiote-castle/src/session/settings/fiote.rs), [parts](../../../crates/fiote-castle/src/session/settings/parts.rs) | Save, Instructions overflow, section gaps, field sizes and placeholders. |
| [Faces](../../../crates/fiote-castle/src/session/faces.rs), [strip](../../../crates/fiote-castle/src/session/strip.rs), [portrait](../../../crates/interface/src/fiote/character.rs), [adapter](../../../crates/interface/src/adapter/fiote.rs) | Tint and contrast, questions, permissions, transparent portraits and wakeups on changes. |
| [Thread rows](../../../crates/cell/src/fiote/threads_view.rs), [talk](../../../crates/cell/src/fiote/talk.rs), [wire types](../../../crates/fiote/src/config.rs), [scripted provider](../../../crates/interface/src/driver/provider.rs) | Waiting, failure, recipients, four-reply limit for Fiote-to-Fiote talk and provider fixtures. |
| [Agent](../../../crates/fiote-castle/src/session/agent.rs), [assistant](../../../crates/fiote-castle/src/session/assistant.rs), [questions](../../../crates/fiote-castle/src/session/questions.rs), [voice](../../../crates/fiote-castle/src/session/voice.rs), [usage](../../../crates/fiote-castle/src/session/usage.rs), [directories](../../../crates/fiote-castle/src/session/directories.rs) | Check the [ledger](#ledger) against actual operations, receipts and scopes. |
| [Provider checks](../../../crates/fiote/src/communication/check.rs), [discovery](../../../crates/fiote/src/communication/discovery.rs), [ChatGPT](../../../crates/fiote/src/communication/chatgpt.rs), [adapters](../../../crates/fiote/src/communication/adapters.rs), [profiles](../../../crates/cell/src/fiote/profiles.rs) | Catalog capabilities, auth reuse, profile selection and reconciliation after Configure. |
| [Placement and thread entry](../../../crates/interface/src/fiote.rs), [thread adapter](../../../crates/interface/src/adapter/boards/threads.rs), [Boards](../../../crates/boards/src/threads/mod.rs), [composer](../../../crates/boards/src/threads/composer.rs), [message tools](../../../crates/boards/src/threads/tools.rs), [messages](../../../crates/boards/src/threads/message.rs) | Reuse the native conversation path. Preserve Record-scoped opening, drafts, workspace tools and permission controls. |
| [Workspace access](../../../crates/interface/src/canvas_host/desk/access.rs), [calls](../../../crates/boards/src/communication.rs), [dictation](../../../crates/media-components/src/speech.rs), [appearance](../../../crates/fiote-castle/src/character.rs) | Parts drawn by other owners inside the conversation. Give them a place in the strip, menu or page and keep their checks. |
| [Look](../../../crates/controls/src/look.rs), [popups](../../../crates/controls/src/popup.rs), [dropdown](../../../crates/controls/src/dropdown.rs), [icons](../../../crates/controls/src/icon.rs), [theme](../../../crates/controls/src/theme.rs) | What the [parts](#parts) are built from. `mixed` derives a color from two theme roles. `keyed` updates rows without rebuilding a page. |
| [Profile fields](../../../crates/nucleus/src/social.rs), [profile media](../../../crates/engine/src/social/profile_media.rs), [Record presence](../../../crates/engine/src/presence.rs), [presence in a session](../../../crates/transport/src/session/collaboration.rs), [reduced motion](../../../crates/interface/src/appearance.rs) | Pictures for faces, the writing signal and its access check, and the motion setting. |
| [Protein Record threads](../../../crates/protein/src/record_threads/mod.rs), [engine threads](../../../crates/engine/src/threads.rs), [messaging](../../../crates/engine/src/actions/dispatch/messaging/threads.rs) | Source relationships, queries, audience, message persistence and delivery. The Fiote session selection already joins tasks and sorts by activity, but reads messages per thread. |
| [Cell Fiote](../../../crates/cell/src/fiote.rs), [mentions](../../../crates/cell/src/fiote/mentions.rs), [history](../../../crates/cell/src/fiote/history.rs), [behavior](../../../crates/cell/src/fiote/behavior.rs), [entry](../../../crates/cell/src/fiote/entry.rs), [intake](../../../crates/cell/src/fiote/intake.rs) | Trace configuration, change counters, mention resolution, participant isolation, waiting, Stop and recovery. |
| [Assistant case](../../../crates/interface/cases/fiote-request.case), [Boards tests](../../../crates/boards/tests/threads.rs), [Protein tests](../../../crates/protein/tests/record_threads.rs), [Cell tests](../../../crates/cell/src/fiote/tests.rs), [workspace trial](../../../crates/cell/tests/geist/fiote_turn.rs) | Extend existing suites. In particular, preserve coverage for remote mention refusal and changing agent instructions. The Assistant case alone cannot prove a normal authenticated conversation. |
