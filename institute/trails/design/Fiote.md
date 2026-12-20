# Stage 0 · Finish testing Fiote

<a id="stage-0"></a>

**20 December 2026 · Stage 0 tested.** [F4 results and Linux build](#results) are ready for the owner's [signed-in trial](30-Direction.md#doit). The scripted runs use disposable participants. F1–F3 landed in main with `7c1e8680c`. This branch continues F4. The earlier Phase 0 in Design.md describes the workspace features already built.

[Start testing](#run) · [Verification queue](#queue) · [Record results](#results) · [Previous evidence](#evidence) · [Code map](#code)

[Design work order](Design.md#plan) · [Original symptoms](#wrong) · [Settled choices](#settled) · [Pages](#pages) · [Parts](#parts) · [Faces and activity](#faces) · [Where everything goes](#ledger) · [F1 Setup](#f1) · [F2 Conversation](#f2) · [F3 Collaboration](#f3) · [F4 Verification](#f4) · [Code map](#code)

**Read this first.** The [results](#results) record the build, measured outcomes and limits of this review. F1–F3 and the control ledger are acceptance criteria. Their original imperative wording describes the intended behavior. An empty box there does not by itself mean missing code. Use the relevant page and control descriptions as you test. No need to replay earlier implementation cycles, open a worktree, recover a scratchpad or start an HTML design exercise.

**What success feels like.** I open Fiote beside Organ, choose my existing account once, start a thread in the Design Record with Design as my usual collaborator and type “Where does adding a contact get confusing?” Design can ask for scoped workspace access and start working here. I can add Research as a regular participant, bring in @Fiote-3 for one message, stop a single reply, pin the conversation and return to the same work tomorrow. After setup and thread creation I think about people, tasks and Records. Model names appear in setup and in New thread. In an existing thread they wait in Thread details. A glance down the sidebar tells me who is in each thread, which ones are moving and which wait for me, before I open any.

**The rule for every pixel.** At rest, something earns its place by helping me read this conversation, write the next message or notice that I am needed. Everything else has exactly one home, with a name I would guess, and the [ledger](#ledger) says where.

<a id="run"></a>

## Start on a second PC

1. Read the repository instructions, the Lince rules and Lingua skills, and the [owner's Records](../Lince.lingua) for `@fiote`, `@learn-fiote`, `@step-fiote-inspect`, `@conversations` and `@protein`. Recheck relevant `|>` rules, including header comments. Keep the prepared learning routes usable without credentials. Record changes to this plan in Markdown.
2. Use the existing checkout. No worktrees. Use disposable Cells, scratch HOME and XDG folders for tests and captures. Never write to the owner's Lince data, settings or Park state. Keep Cargo outputs under the repository's `target/`, with source changes outside it. Run every local Cargo command through nix shell. No compatibility shims. Use fake accounts, providers and peers. Keep credentials out of logs, screenshots and fixtures.
3. From the repo root inspect `git status -sb` and `git rev-parse HEAD`. To repeat a recorded run, use its tested revision. For new work, check which Fiote changes are on main before choosing the starting point. Preserve unrelated edits. Record the exact revision under test. No need for the old `fiote-cell` branch. If using a new `fiote-*` branch for fixes, the [Fiote workflow](../../../.github/workflows/fiote.yml) runs on push. It also supports manual dispatch on main. A newer run on the same ref cancels the previous one.
4. Get a fresh Actions run for the revision being tested. [The script](../../../.github/test-fiote.sh) covers check, cell, coverage, castle, interface and cases. Inspect **all six** jobs and both JSON reports. The cases job runs the bundled Fiote suite on the null host, then draws the project cards, the restart, the two window sizes and the Protein filter in the Linux test image. Use the debug binary from that same run for hardware screenshots. The artifacts expire after seven days. An old green run is historical evidence only.

### Get and exercise the binary

On a Linux machine with GitHub CLI access, use the Actions UI or these Bash commands from the repository root. Dispatch once if there is no usable run. Substitute the current branch for main when testing fixes. Check the run SHA against the intended commit before continuing.

```bash
repo=lince-social/lince
ref=fiote-stage-0-candidate
gh workflow run fiote.yml --ref "$ref" -R "$repo"
gh run list -R "$repo" --workflow fiote.yml --branch "$ref" --limit 5
```

After the matching run finishes, keep the same shell for the download and capture steps. Use a fresh output directory for each attempt.

```bash
read -rp 'Fiote Actions run ID: ' run
sha=$(gh run view "$run" -R "$repo" --json headSha --jq .headSha)
printf 'Run %s, checkout %s\n' "$sha" "$(git rev-parse HEAD)"
mkdir -p target
out=$(mktemp -d "$PWD/target/fiote-review.XXXXXXXX")
gh run download "$run" -R "$repo" -n "fiote-interface-$sha" -D "$out"
gh run download "$run" -R "$repo" -n "fiote-pictures-$sha" -D "$out/actions"
bin="$out/lince-interface"
chmod +x "$bin"
ls -l "$bin" "$out/fiote-cases.json" "$out/actions/fiote-pictures.json" "$out/project-plan.castle"
```

On NixOS, if the downloaded ELF needs a local loader, use `patchelf` from a Nix shell on the downloaded copy only. Copy the interpreter and RPATH from a working native Lince binary built for this machine. Make Vulkan available to the headless host through the local Vulkan loader and driver libraries. Record any local patch, GPU and driver. Keep GitHub authentication outside the disposable Lince session.

```bash
(
  set -eu
  export HOME="$out/home" XDG_CONFIG_HOME="$out/config" XDG_STATE_HOME="$out/state"
  export XDG_DATA_HOME="$out/data" XDG_CACHE_HOME="$out/cache" XDG_RUNTIME_DIR="$out/runtime"
  mkdir -p "$HOME" "$XDG_CONFIG_HOME" "$XDG_STATE_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$out/pictures"
  mkdir -m 700 "$XDG_RUNTIME_DIR"
  unset DISPLAY WAYLAND_DISPLAY LINCE_DATA_DIR LINCE_INTERFACE_DATA
  "$bin" drive --host headless --pictures "$out/pictures" \
    institute/trails/design/evidence/fiote/look-*.case > "$out/walks.json"
  "$bin" drive --host headless --pictures "$out/pictures" \
    crates/interface/cases/fiote-workspace.case \
    crates/interface/cases/fiote-workspace-reopen.case > "$out/workspace.json"
)
```

The [four walks](evidence/fiote/) currently request 13 pictures per preset. Compare the 52 original views across Dark, Light, Comfy Pink and Moss. Inspect the rendered text, geometry and interaction states. A successful walk establishes reachability only. Extend the walks or add focused fixtures for missing states. Keep extra views identifiable separately. Add new bundled cases to [the suite](../../../crates/interface/src/driver/suite.rs). Collect all failures, fix related issues together, rerun the suite and repeat affected captures.

<a id="queue"></a>

## Verification queue in execution order

### 1. Verify the nine fixes from cycle 6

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

**Exit.** Verify the agent-testable items above on the candidate build. Fix reproducible Fiote failures and repeat affected tests. Report any remaining blockers explicitly. Give the owner the exact build and [signed-in steps](30-Direction.md#doit) for **stage B**. The personal account, real-provider workspace acceptance and [Organ pilot](Design.md#pilot) belong to the owner. Leave [Geist and physical Park verification](Design.md#deferred-geist) deferred. Neither is required to start this work.

### 20 December 2026 · Starting on the canvas

**Why another round.** The original tour started on a Record. The desktop fixture supplied a conversation and answered its permission request internally. Neither check sent the first message from a blank canvas and pressed **Allow here** in the visible Castle. Trying that on the earlier candidate exposed three problems. Automatic required a Record, the new thread could have a blank title and a request could be waiting for a different Fiote from the one the Castle still showed.

**[51b4df0d5](https://github.com/lince-social/lince/actions/runs/50689081613)** fixed the parent of new threads, the scope of the on-screen decision and the search for nearby space. Check, coverage, Castle and interface passed. Cell passed 131 and failed one. Cases passed 11/12. The frame still expected a send with no Record to fail. The new Cell assertion also confused the saved parent with a fixed recipient. The revised checks read the actual parent from the sidebar and verify that **To** remains **Automatic**. A local rerun of the frame on that binary connected the provider from the failed message and used **Ask again**. The same message received a reply without a duplicate. An independent loopback endpoint exercised Automatic, a named Fiote, two simultaneous decisions and an existing nearby note on the downloaded binary. All four runs passed, with 97, 106, 123 and 121 steps respectively.

**What now gets tested.** The [new conversation](../../../crates/interface/cases/fiote-workspace.case) starts with an empty canvas. A [loopback endpoint](../../../crates/interface/src/driver/provider.rs) issues ordinary tool calls and checks the desktop's responses. After approval it creates a heading, an editable note, a Square and a detail. The next turn reads the person's changed note before saving the four pieces together and putting a copy on the canvas. Each Square controls its own detail. The [restart](../../../crates/interface/cases/fiote-workspace-reopen.case) runs in a separate process with the endpoint offline. It reopens the two independently edited notes, checks the saved model, adds a third copy from **Custom Castles** and presses the new button twice. The interface archive includes the same four-piece file as `project-plan.castle`. Only that file is taken from the test workspace.

**[54487973d](https://github.com/lince-social/lince/actions/runs/50692176480)** passed all six jobs. The [case report](https://github.com/lince-social/lince/actions/runs/50692176480/artifacts/17393104395) and the local run agreed on 14/14 cases and 1,400 steps. The first version of the restart case exercised both cards but stopped before adding a third from the library.

**What the first pictures missed.** Five tool transcripts appeared as five extra conversations. Reopening a thread while approval was pending could leave “Working…” on a completed step because the new subscription restarted its revision counter. The thread list now follows actual conversations and the adapter carries revisions through a switch. Only a pending request uses the strip. Active grants and sketch sharing are under **Workspace access**. The last revocation returns focus to **Message**. A two-minute unanswered request expired locally without leaving a decision or a new placement.

**Checking the actual text.** In Comfy Pink the project heading, button and detail initially painted zero text pixels. The controls still worked. Moss cropped the same text. New short pieces now reserve space for a line and its border. The [drawing checks](evidence/fiote/review.py) look for both containment and painted glyphs on each of the three labels, before and after copying. The narrow thread title now clips inside its column and leaves the menu clear.

**Who needs me?** The first pictures still said “Design is working…” alongside a request for permission. With two requests the composer said both were working. Both statements persisted for the full 30-second checks. The activity line now leaves off anyone awaiting a decision on this computer. Other speakers and the individual **Stop** choices stay available. The sidebar marks both faces and names the first queued request, matching the one above the composer.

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

**Owner handoff.** Use the [GPU-tested binary](https://github.com/lince-social/lince/actions/runs/50678160471/artifacts/17388495722) for [stage B](30-Direction.md#doit) in a chosen workspace, then run the [Organ pilot](Design.md#pilot). The simulated evidence cannot establish account entitlement, live inference or the cause of the original save report on the owner's machine. Live and model-dependent voice fixtures require their own credentials, models or recordings. The independently assigned Geist journey needs its bounded worker. Leave that verification and physical Park testing with their separate owners. M10 remains accepted and N25 remains outside Fiote.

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
Search                     +  │ Redesigning Organ                              …
                              │ Design · Organ Castle, can edit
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
                              │ To  [De] Design, [Re] Research
                              │ Message…
Settings                      │ +                                              ↑
```

`[  ]` is a Fiote and `(  )` a person, overlapping in the build. `◌` turns while a Fiote works, `…` steps while a person writes, `?` waits for you.

**Sidebar.** Search and New thread on one line. **Needs you** appears only when something waits for you: a mention, a question, a permission, a failed reply. Then Pinned, then Recent by last activity. A row starts with the [faces](#faces) of who is in the thread, then the title and time, then one line: what is happening now in words, or the source Record when nothing is. The faces carry the [activity](#activity), so a glance down the list shows what moves, what is still and what waits for you. Hover or focus shows the last message. The row's accessible name says all of it in words. Focusing Search opens the filters: Record, Protein, participant, this workspace, and **Group by Record**. An active filter stays visible as one removable line with its count, “Open work · 4 threads ×”. The list never reorders under the pointer. Settings stays at the bottom.

**Header.** The title, editable in place. Under it the source Record, which opens that Record. If this thread has workspace access, its scope follows and opens a small popover with **Share sketch view**, what is shared and **Revoke**. At the right, **…** holds Rename, Pin, Open task, Call, Place on canvas, Thread details and Delete thread. When a call is live, one line appears here with who is in it and Join.

**Transcript.** Text runs at most 720 px wide, however wide the Castle is. The author's face, name and time appear when the author changes. Your own messages have no face. While a person writes here, their face and moving dots sit below the last message with “Gabriel is writing…”. A reply that is not next to its question quotes the first words of it. Everything a Fiote did becomes one line at the end of its reply, “Added 2 notes · 6 steps”, with Undo where undo is possible. Opening it shows the plan, each step, its output and diff. A proposal reads “Proposed” and has Review. An applied change reads as what happened. Message actions appear on hover and on keyboard focus: Reply, Copy, Edit, Read aloud, Delete. New text keeps the view at the end only if it was there. Otherwise **New reply ↓** waits at the bottom.

**The one place that asks.** Permissions, private questions, sign-in requests, changed instructions and a recovered voice request all use the same strip above the composer. It says who is asking, for what, and what will happen. One at a time, most urgent first, with “1 of 2” when there are more. Nothing else in the conversation interrupts.

**Composer.** To, the text, then **+** and Send. To always states, with faces and names, who the next message will address, including an `@mention` just typed. While a Fiote writes, Stop sits beside Send, because you can keep writing. With several replies, Stop opens the list of names and **Stop all**. **+** holds three groups. Attach files, Paste image, Record or link. Steps, Question. Dictate, Voice conversation, Commands, Send as plain text. Typing `@` or `/` is the fast route to the same lists. The microphone moves next to Send once a speech model or endpoint works.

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
                          │ Design       Model A · Automatic               ▾
                          │ Research     Model B · High                    ▾
                          │
                          │ To  Design, Research
                          │ Message…
                          │ +                                              ↑
```

The caret is in the message. Everything above is already filled in, so the whole path is **+ → type → Enter**. **In** is the Record you came from. Without one it is the Fiote's own threads, and a thread with only people asks for a Record. Each Fiote in To gets one line for its model and thinking. People get none. Choosing a different model opens the same [model picker](#parts) used everywhere, affects this thread only and offers “Use for Design from now on”. **Automatic** is the first entry in To and shows “Lince picks who answers” in place of model lines. A Fiote that cannot answer is marked here, before sending, with its repair. If a default recipient lacks access to this Record, leave it out and say so.

<a id="p-details"></a>

### Thread details

A page with five short sections. Each shows its current answer and opens for the rest.

1. **Who answers.** Each Fiote with its model, thinking and speed in this thread. Agent programs list the options they offer. **Use Fiote's settings again** replaces both reset buttons.
2. **Instructions.** What this thread started with, ancestor first, and the context sent. If they changed since, **Use the new instructions**, available when no reply is running.
3. **Use.** Context used of its limit, tokens per reply, cost when reported. “Not reported” when it is unknown. Private to this account.
4. **Folders.** The working folder and any added ones, with Browse and Remove.
5. **Outside access.** Open a connection for another app, copy it, copy its private token, close it. Closing revokes the token.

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

**The list.** One row per account: name, a safe hint, its [state](#states) and who uses it. At most one button, the next useful step. A healthy account has none.

**Add** opens **Connect a provider**. Found on this computer comes first, with **Use it**. Then **Continue with ChatGPT**, which opens the browser. Then one searchable field for every service that takes a key. **More ways** holds a custom endpoint, another agent program and an outside app. Choosing one asks only for what that one needs. While the browser is open: “Finish in your browser”, Open again, Copy link, Cancel. It notices completion by itself. Connecting from an empty Fiote saves the account, picks a usable model for that Fiote, says which, and returns to the waiting message.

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
Redesigning Organ           ⤢  …
Design                                        10:42
The first place I had to guess was the page name.

To  Design
Message…
+                                                 ↑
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
