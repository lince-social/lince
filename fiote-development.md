# Fiote development

This checklist covers the Fiote Development conversation with TAK, both screenshots and the follow-up requests. The [speed and context report](fiote-fast-and-lean.md) follows up on TAK's interrupted investigation. Each checked item needs an implementation and a verification result.

## Scope and responsibilities

| Area | Responsibility | Acceptance criterion |
| --- | --- | --- |
| Conversation | Transcript agent | People see the user request and the final answer. Earlier updates and tools are easy to inspect in order. |
| Harness | Service agent | Native and external agents respect local selections and permissions. Forecasts catch up after writes. |
| Streaming and context | Runtime agent | Slow saves stay off the provider read path. The context display matches the request and the draft. |
| Integration | Lead | Own the Markdown, review changes, run isolated checks and live tests, verify CI and publish coherent changes. |

## Instructions and skills

- [x] Build the system prompt from the configured chain, root first and recipient last, exactly once. Keep identity, permissions, routing and revision checks in code. Avoid inserting canvas, delegation, Record or folder tutorials into every turn.
- [x] Keep user-edited ancestors intact. Distinguish the original shared Lince Fiote preset from a neutral root. Keep pinned instructions across compaction and support explicit refresh.
- [x] Separate startup context from system instructions. Make startup content local, editable and visible. Allow a project-only Fiote to avoid Lince knowledge, even when the desktop is available.
- [x] Seed versioned Markdown skills under the active Lince directory. Support reading, creating, editing and removing skills. Keep skill discovery separate from tool permissions. Never replace a user's edits on restart.
- [x] Configure additional skill directories, startup selections and exclusions in Fiote management. Show where each item comes from. Load Lince concepts, tools, recipes and deeper references only as requested. Users must not need the Lince repository.
- [x] Keep core discovery small. Make full tool schemas available by capability and avoid repeated instructions. Distinguish context for native models and external agents.
- [x] Record manual setup, the shared defaults and the effect of a per-Fiote override. Show how to grant self-management without granting access to other Fiotes' skills. Follow the [Agent Skills file layout](https://agentskills.io/specification) and [progressive discovery](https://developers.openai.com/codex/skills).
- [x] Ensure a changed tool selection takes effect for external sessions. Distinguish Lince-provided MCP tools from tools configured by the external program.
- [x] Omit instructions about unavailable tools from the MCP handshake. Restore a long thread on a fresh external session without exceeding its input limits. Show when only part of the history was sent.

## Composer and configuration

- [x] Use a small unfilled disclosure arrow for tool transcripts, with an accessible name and expanded state. Give the transcript a slightly darker surface.
- [x] Keep the user's message and the final answer visible as full messages. Put intermediate Fiote messages inside one disclosure immediately above the final answer. Open it while working and collapse it when the turn ends. Preserve the original editable text and journal.
- [x] Group commands, tool calls and skill use under the intermediate update that preceded them. Hide raw previews until expanded. Keep failures, permission requests, retry actions and canvas change results reachable.
- [x] Keep expanded workspace steps above the answer, even when there was no progress message before the first tool. Check the positions of the controls and text after repeated expansion.
- [x] Verify tool-only turns, interrupted replies, two consecutive turns, overlapping authors, long paginated histories and an external agent with several message boundaries.
- [x] Distinguish configuration buttons, including the folder chooser, from their page background.
- [x] Test scrolling to the last skill in tall lists. Preserve access to Save and Cancel in a narrow panel.
- [x] Add a thin, clickable context meter the width of the composer. Update the draft segment while typing. Keep a readable breakdown for small screens and keyboard users.
- [x] In Automatic threads, inspect the last Fiote that replied, including after a restart. Keep the recipient set to Automatic. Avoid showing a previous thread's context or the last Fiote viewed in Settings.
- [x] Show system, skills, tool definitions, tool calls and results, user and assistant history, summaries and draft. Inspect supplied content where available. Label estimates, hidden provider state and attachments accurately. Keep structured credentials and opaque provider replay data out of the inspector.
- [x] Expose the context limit and automatic compaction point. Use a common harness threshold for native compaction, local summaries and supported external agents. Explain any capability gaps.
- [x] Recover from oversized summaries without silently losing the request, instructions, tool receipts or history. Distinguish context capacity from the cumulative per-turn budget.
- [x] Recover from a saved provider checkpoint that is larger than a newly selected context limit.
- [x] Verify that an ordinary Relation view leaves Fiote's sketch positions alone. Keep a sketch and the conversation visible together after Show on canvas, including on a second display.

## Streaming and verification

- [x] Keep reading the provider stream while a save is pending. Combine intermediate updates, preserve human edits and flush final or interrupted text. Keep single-writer ordering and avoid replaying effects.
- [x] Keep text received during a failed write and preserve the error. Keep external-agent permission requests, text, tool activity and final saves ordered under storage delays.
- [x] Test long replies over the ordinary message tool's size limit. Keep the external tool's input limits in force.
- [x] Measure request preparation, first and last provider text, first completed save, total save time and tool timeline time separately. Capture actual service tier, cached input and reasoning counts when reported. A completed save precedes the desktop paint.
- [x] Investigate forecast invalidations, repeated full database copies, lock waits and transcript writes. Coalesce projection requests during writes, cancel superseded calculations, keep the existing invalidation rules and retry locked edits with the same operation ID.
- [ ] Compare the same prompts, model, reasoning and tier across native chat, tool-only, mixed text and tools, and an external agent. Check cold and warm connections and prompt cache hits. Measure optimized builds.
- [x] Verify a fresh install, an existing pinned thread, offline use, disabled skills, a project without Lince, a long tool conversation, concurrent typing, cancellation, restart and a failed compaction.
- [x] Check the real signed-in ChatGPT adapter and an isolated Ollama server with small synthetic requests and one read-only tool. Exercise the full native service against a temporary project as a separate check.
- [x] Include the regression suites in manual CI. Record the result of each suite and any unresolved issues here.
- [x] Exercise the repaired connection with a configured startup skill and exactly one user question. Check the toolbar trigger, message focus, save feedback and both context-meter walkthroughs.
- [x] Restore an Ollama sketch offline and verify it can be saved and copied when Edit covers the left side of the canvas.

## Choosing what a Fiote receives

Open **Settings → Fiotes → the Fiote → Context for this Fiote**. Select a skill for startup when its instructions should always be present. Leave it available for occasional tasks. Exclude it to hide it from discovery. The short `using-skills` guide is the default startup selection. Lince reference material is available on demand. Tool selections and working directory permissions are separate. Making a command visible in the settings cannot grant permission to run it.

For a project-only Fiote, turn off Lince tools, select the project folder and access level, and choose whether to load the project's `AGENTS.md`. Check the ancestor descriptions as well. Existing descriptions are user data. Editing the default on a new installation does not shorten an old description. A thread keeps the prompt sources from its first response. For a named Fiote with changed instructions, open **Thread details → Instructions → Use the new instructions** to refresh them.

Under the active Lince data directory, the layout is as follows.

| Relative path | Purpose |
| --- | --- |
| `fiote/skills/<name>/SKILL.md` | Shared skills. A Markdown file begins with YAML front matter containing a name and description. The bundled guides work without a source checkout. |
| `fiote/context/default.json` | Editable defaults for Fiotes without personal overrides. |
| `fiote/context/<record>.json` | Per-Fiote selections. Use shared defaults to remove this override. |
| `fiote/context/<record>/<name>/SKILL.md` | Private skills the owner allows this Fiote to manage. |

Changing a startup selection leaves every file in place. Additional skill folders are read-only through the skill tool. Enable private skill management only when you want the Fiote to create, edit or remove its own instructions or change which allowed skills it loads. File and shell access have their own scope. Granting commands in a home directory is much broader than granting project tools in a single repository.

### Editing the local defaults

The settings panel shows the active file path. To change what new Fiotes receive, edit the shared file. A per-Fiote file stores a complete selection. Choose **Use shared defaults** and save to follow the shared file again. This keeps private skills on disk.

| Setting | Fresh installation | Effect |
| --- | --- | --- |
| `skills` and `manage` | Enabled and disabled, respectively | A Fiote can list and read skills. Enable management for private edits and changes to startup selections. |
| `startup` and `excluded` | Only `using-skills` at startup, no exclusions | Use skill folder names. Excluded skills are skipped even if they appear in the startup list. |
| `directories` | Empty | Add absolute paths to libraries. A shared skill takes priority over a matching name in an extra library, followed by private skills. |
| `lince_tools` and `workspace` | Both enabled | Allow Lince tools and, when available, the canvas. Disabling Lince tools also hides guides named `lince-*`. |
| `project_guidance` | Enabled | Include the attached project's `AGENTS.md` in native requests when available. |
| `disabled_tools` | Empty | Omit specific tool names. An external agent's separately configured tools remain under its control. |

In the native chat, **Chat only** removes tools and startup skills. An investigation restricted to reading project files also skips startup skills. If a skill is missing, check the selected mode, exclusions, folder name and path before adding more instructions to the system prompt.

### Reading the meter

The meter shows a byte estimate of the last input Lince prepared plus the current draft. Click it to inspect the breakdown. In an Automatic conversation the last reply identifies whose context you see. Before the first request the estimate covers only the selected system instructions and the draft. A dash means there is no reliable estimate yet. The draft byte count stays visible as you type.

Small colored segments have a minimum visible width. The provider's token count can differ. Previews have size limits. Keep secrets out of free text, including tool output.

Leave the context limit empty to track the selected model, up to 512 KiB for native requests. Enter 8–512 KiB to set a smaller working budget. The automatic threshold is 80% of the effective budget. The separate turn budget counts usage across calls and summaries. A long tool loop can reach that budget even when every individual request fits.

An external agent controls its own private instructions, connections and history. Fiote controls what Lince offers it. Automatic external compaction requires the agent to report usage and offer a no-argument `/compact` command. Lince estimates three bytes per token for this comparison.

## Verification notes

- A first debug smoke test on a scratch connection completed two text requests on ChatGPT and two on local Ollama. A simulated writer delayed each save by 250 ms. Each ChatGPT response produced 59 distinct text updates and reached the sink in four or five writes. This tests delivery under delay. It does not benchmark the optimized desktop.
- A second pass ran the same synthetic prompts and a tool lookup on each adapter. Both returned the test code after exactly one call. The native ChatGPT responses reported default service tier, zero cached tokens and zero reasoning tokens for these short prompts. No cache benefit can be inferred from this sample.
- Full-service tests with a temporary database and scratch folder verified exact file contents, context on a follow-up, and one delegation to a second Fiote that inherited its project directory. The active account was used through the access-only test fixture. The live thread, user prompts and connection settings were left alone.
- Ten projection tests passed, including overlapping writers, supersession, expiry, publication failure and matching memory and disk snapshots. The delay is bounded so a long turn can still refresh a forecast. No observation on the original database after installing the new code is required to run these tests.
- The targeted runtime pass had 67 passing tests across streaming, native requests, compaction, context accounting, workspace access and command cancellation. Tests cover a model that exceeds the summary limit twice, a current message too large to fit, UTF-8 at truncation boundaries and a slow writer that receives 1,000 text changes.
- The board checks passed 27 library and 25 thread tests. They exercised a running turn that finishes, transcripts opened on demand, Unicode progress text, final-answer copying, a missing root on a long page, interrupted turns, interleaved messages, tools before the first external update and explicit ChatGPT commentary without tools. New native turns record the length and digest of text before each tool. If that prefix was edited or the original boundary is missing, Fiote keeps the unverified text visible.
- All 57 Fiote interface library tests passed. These cover the draft meter, inspecting long Unicode text, paging the details panel, scrolling to the last skill, a 230-pixel-wide settings panel, cancelling edits, retaining changes typed while a save is pending and preventing a previous save timer from clearing a later confirmation. A restored session test opens the tool results and scrolls to the copy control.
- Six focused service tests passed for context inspection, Automatic routing, separate Fiote sessions, history after a change in defaults, large attachments and the limits on previews.
- The 22 follow-up tests passed for delayed and failed writes, interruption, permission ordering, Unicode streaming, resuming an agent and lowering the limit below a saved checkpoint. The repeat live Ollama check followed the removal of its extra buffering timer. Each of its two text replies delivered 80 updates in seven writes. It also completed the read-only lookup.
- All 19 focused service checks passed. These include simultaneous human edits and stop, complete and interrupted 300,000-byte replies containing escaped Unicode text, the unchanged limits on model-initiated writes, disabled management from a delegated session, selecting a new external session when its tools change, the compaction command and bounded replay.

## Integration history

The [first Actions run](https://github.com/lince-social/lince/actions/runs/52394869574) passed the compilation, service, coverage, interface and Castle checks. The first walkthrough passed 19 of 36 cases. It caught an inaccessible part of the skills list, outdated expectations for the new meter and the repair fixture, plus moving or offscreen canvas controls. Six dependent reopen cases could not run after their setup failed. A separate run of the earlier desktop build also reproduced the moving composer and a sketch that slipped offscreen after being framed.

The first screenshot job hit its time limit. The old build reproduced a moving query editor on the default Graph workspace. The same binary passed all 59 diagnostic steps on a new workspace without the graph. The fix separates the Relation view's card layout from the physics of other canvas items. An explicit sketch reveal also stops the camera from following the conversation on that display.

The [second Actions run](https://github.com/lince-social/lince/actions/runs/52413766752) passed the same five jobs, including 177 service tests, six external-agent integration tests and 108 interface tests. The walkthrough passed 35 of 36 cases. After a successful offline reopen the last case clicked under the Edit panel. The revised test moves the view after opening Edit and checks the panel and note are side by side before selecting the note. On the same CI binary, the Ollama and offline reopen pair passed all 181 steps, including editing the copy independently of the original.

The [third Actions run](https://github.com/lince-social/lince/actions/runs/52418834311) verified the Edit panel correction. All six jobs passed, including 36 walkthroughs without rendering and 74 rendered scenarios.

Reviewing the screenshots exposed two issues the original checks missed. An Automatic thread displayed zero despite having a saved request, and expanded workspace steps could appear below the answer. The [follow-up run](https://github.com/lince-social/lince/actions/runs/52423693277) covers both fixes at [3014f651b](https://github.com/lince-social/lince/commit/3014f651b4f16c81c1e438f1225846021267843a).

| Job | Verification |
| --- | --- |
| Check | Both compilation checks passed, including the test targets. |
| Cell | 178 Fiote service tests passed, plus a turn test and six external-agent tests. |
| Coverage | Three coverage checks passed. Both MCP pairing tests passed at each of three socket path lengths. |
| Castle | The Fiote library passed 116 tests. Other passing suites included streaming and compaction, 25 thread tests, 57 Fiote interface tests and six external-agent protocol tests. |
| Interface | 108 selected interface tests passed, plus the media and loopback checks. |
| Cases | All 36 walkthroughs without rendering passed in 3,136 steps. The scripted Ollama and offline reopen cases account for 198 steps. All 74 rendered scenarios passed in 7,406 steps. |

In the rendered examples the 63-byte draft showed `<1%` and `+63 B`. Reopening the Automatic thread offline showed 3% usage. The inspector attributed 245 B to skills, 14.5 KiB to tool definitions, 627 B to calls and 3.4 KiB to results. Those numbers apply to the scripted example. The collapsed and expanded screenshots both kept the answer below the activity. The separate Demeter walkthrough opened the activity, its three calls and a failed tool's transcript, then closed the activity and verified the transcript disappeared.

All six jobs passed on the follow-up run. The optional optimized desktop trial was outside this debug run. The like-for-like performance comparison remains open.
