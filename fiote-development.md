# Fiote development

This checklist covers the Fiote Development conversation with TAK, both screenshots and the follow-up requests. It is separate from the report TAK was asked to write. Each checked item needs an implementation and a verification result.

## Work in progress

| Area | Responsibility | Acceptance criterion |
| --- | --- | --- |
| Conversation | Transcript agent | People see the user request and the final answer. Earlier updates and tools are easy to inspect in order. |
| Harness | Service agent | Native and external agents respect local selections and permissions. Forecasts catch up after writes. |
| Streaming and context | Runtime agent | Slow saves stay off the provider read path. The context display matches the request and the draft. |
| Integration | Lead | Own the Markdown, review changes, run isolated checks and live tests, verify CI and publish coherent changes. |

## What happened

- The native ChatGPT connection uses Lince's own browser sign-in and sends streaming requests to the OpenAI Responses API. External agent programs have a separate path.
- A greeting used 5,399 input tokens. The next reply used 5,453 input tokens and 1,093 output tokens. Its first saved text arrived after 2.2 seconds. Finishing took 8 minutes 43 seconds in total and involved 1,089 saved text edits.
- The first attempt at the report stopped with a locked database. The retry reached 79,046 input tokens in one request, then stopped because an automatic summary was too long. The history survived. TAK did not finish the report on either attempt.
- On the retry, a request for tools alone returned 434 output tokens in about 11 seconds. A request with a short visible paragraph and a command took about 96 seconds for 151 tokens. These are application timings. The model's raw text generation speed was not recorded.
- During one 62-second observation, seven new schedule forecast snapshots each grew to 859 MB. Changes to message text and facts invalidate the projection cache. The exact share of the delay caused by forecasts is unknown.
- TAK's hypothesis about restarting a Codex binary does not apply to the native ChatGPT connection. Lince signs in through a browser and makes its own HTTP request. See [OpenAI's direct inference guide](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference). An independently configured external agent may run another program.
- The original shared description and TAK's description together contained 1,843 characters. The assembled prompt contained about 6,690 before attaching a project. The instructions tool repeated it. The retry also used maximum reasoning effort. Measure actual tier, reasoning and cache use separately from wall time.
- The ChatGPT adapter waited for each collaborative write. That path checks access, calculates an edit and commits a change before it reads more text. The original thread cannot establish a server token rate. See [OpenAI latency guidance](https://developers.openai.com/api/docs/guides/latency-optimization).

## Instructions and skills

- [x] Build the system prompt from the configured chain, root first and recipient last, exactly once. Keep identity, permissions, routing and revision checks in code. Avoid inserting canvas, delegation, Record or folder tutorials into every turn.
- [x] Keep user-edited ancestors intact. Distinguish the original shared Lince Fiote preset from a neutral root. Keep pinned instructions across compaction and support explicit refresh.
- [x] Separate startup context from system instructions. Make startup content local, editable and visible. Allow a project-only Fiote to avoid Lince knowledge, even when the desktop is available.
- [x] Seed versioned Markdown skills under the active Lince directory. Support reading, creating, editing and removing skills. Keep skill discovery separate from tool permissions. Never replace a user's edits on restart.
- [x] Configure additional skill directories, startup selections and exclusions in Fiote management. Show where each item comes from. Load Lince concepts, tools, recipes and deeper references only as requested. Users must not need the Lince repository.
- [x] Keep core discovery small. Make full tool schemas available by capability and avoid repeated instructions. Distinguish context for native models and external agents.
- [x] Record manual setup, the shared defaults and the effect of a per-Fiote override. Show how to grant self-management without granting access to other Fiotes' skills. Follow the [Agent Skills file layout](https://agentskills.io/specification) and [progressive discovery](https://developers.openai.com/codex/skills).
- [ ] Ensure a changed tool selection takes effect for external sessions. Distinguish Lince-provided MCP tools from tools configured by the external program.

## Composer and configuration

- [x] Use a small unfilled disclosure arrow for tool transcripts, with an accessible name and expanded state. Give the transcript a slightly darker surface.
- [x] Keep the user's message and the final answer visible as full messages. Put intermediate Fiote messages inside one disclosure immediately above the final answer. Open it while working and collapse it when the turn ends. Preserve the original editable text and journal.
- [x] Group commands, tool calls and skill use under the intermediate update that preceded them. Hide raw previews until expanded. Keep failures, permission requests, retry actions and canvas change results reachable.
- [x] Verify tool-only turns, interrupted replies, two consecutive turns, overlapping authors, long paginated histories and an external agent with several message boundaries.
- [x] Distinguish configuration buttons, including the folder chooser, from their page background.
- [x] Add a thin, clickable context meter the width of the composer. Update the draft segment while typing. Keep a readable breakdown for small screens and keyboard users.
- [x] Show system, skills, tool definitions, tool calls and results, user and assistant history, summaries and draft. Inspect supplied content where available. Label estimates, hidden provider state and attachments accurately. Keep structured credentials and opaque provider replay data out of the inspector.
- [ ] Expose the context limit and automatic compaction point. Use a common harness entry point for native compaction, local summaries and supported external agents. Explain any capability gaps.
- [x] Recover from oversized summaries without silently losing the request, instructions, tool receipts or history. Distinguish context capacity from the cumulative per-turn budget.

## Streaming and verification

- [ ] Keep reading the provider stream while a save is pending. Combine intermediate updates, preserve human edits and flush final or interrupted text. Keep single-writer ordering and avoid replaying effects.
- [x] Measure request preparation, first and last provider text, first completed save, total save time and tool timeline time separately. Capture actual service tier, cached input and reasoning counts when reported. A completed save precedes the desktop paint.
- [x] Investigate forecast invalidations, repeated full database copies, lock waits and transcript writes. Coalesce projection requests during writes, cancel superseded calculations, keep the existing invalidation rules and retry locked edits with the same operation ID.
- [ ] Compare the same prompts, model, reasoning and tier across native chat, tool-only, mixed text and tools, and an external agent. Check cold and warm connections and prompt cache hits. Measure optimized builds.
- [ ] Verify a fresh install, an existing pinned thread, offline use, disabled skills, a project without Lince, a long tool conversation, concurrent typing, cancellation, restart and a failed compaction.
- [x] Check the real signed-in ChatGPT adapter and an isolated Ollama server with small synthetic requests and one read-only tool. Exercise the full native service against a temporary project as a separate check.
- [ ] Include the regression suites in manual CI. Record the result of each suite and any unresolved issues here.

## Choosing what a Fiote receives

Open **Settings → Fiotes → the Fiote → Context**. Select a skill for startup when its instructions should always be present. Leave it available for occasional tasks. Exclude it to hide it from discovery. The short `using-skills` guide is the default startup selection. Lince reference material is available on demand. Tool selections and working directory permissions are separate. Making a command visible in the settings cannot grant permission to run it.

For a project-only Fiote, turn off Lince tools, select the project folder and access level, and choose whether to load the project's `AGENTS.md`. Check the ancestor descriptions as well. Existing descriptions are user data. Editing the default on a new installation does not shorten an old description. A pinned thread keeps its original prompt sources until you refresh its instructions.

Under the active Lince data directory, the layout is as follows.

| Relative path | Purpose |
| --- | --- |
| `fiote/skills/<name>/SKILL.md` | Shared skills. A Markdown file begins with YAML front matter containing a name and description. The bundled guides work without a source checkout. |
| `fiote/context/default.json` | Editable defaults for Fiotes without personal overrides. |
| `fiote/context/<record>.json` | Per-Fiote selections. Use shared defaults to remove this override. |
| `fiote/context/<record>/<name>/SKILL.md` | Private skills the owner allows this Fiote to manage. |

Changing a startup selection leaves every file in place. Additional skill folders are read-only through the skill tool. Enable private skill management only when you want the Fiote to create, edit or remove its own instructions or change which allowed skills it loads. File and shell access have their own scope. Granting commands in a home directory is much broader than granting project tools in a single repository.

The meter shows a byte estimate of the last input Lince prepared plus the current draft. Click it to inspect the breakdown. Small colored segments may have a minimum visible width. The provider's token count can differ. Previews have size limits. Keep secrets out of free text, including tool output.

Leave the context limit empty to track the selected model, up to 512 KiB for native requests. Enter 8–512 KiB to set a smaller working budget. The automatic threshold is 80% of the effective budget. The separate turn budget counts usage across calls and summaries. A long tool loop can reach that budget even when every individual request fits.

An external agent controls its own private instructions, connections and history. Fiote controls what Lince offers it. Automatic external compaction requires the agent to report usage and offer a no-argument `/compact` command. Lince estimates three bytes per token for this comparison.

## Verification notes

- A first debug smoke test on a scratch connection completed two text requests on ChatGPT and two on local Ollama. A simulated writer delayed each save by 250 ms. Each ChatGPT response produced 59 distinct text updates and reached the sink in four or five writes. This tests delivery under delay. It does not benchmark the optimized desktop.
- A second pass ran the same synthetic prompts and a tool lookup on each adapter. Both returned the test code after exactly one call. The native ChatGPT responses reported default service tier, zero cached tokens and zero reasoning tokens for these short prompts. No cache benefit can be inferred from this sample.
- Full-service tests with a temporary database and scratch folder verified exact file contents, context on a follow-up, and one delegation to a second Fiote that inherited its project directory. The active account was used through the access-only test fixture. The live thread, user prompts and connection settings were left alone.
- Ten projection tests passed, including overlapping writers, supersession, expiry, publication failure and matching memory and disk snapshots. The delay is bounded so a long turn can still refresh a forecast. No observation on the original database after installing the new code is required to run these tests.
- The targeted runtime pass had 67 passing tests across streaming, native requests, compaction, context accounting, workspace access and command cancellation. Tests cover a model that exceeds the summary limit twice, a current message too large to fit, UTF-8 at truncation boundaries and a slow writer that receives 1,000 text changes.
- The latest board pass had 27 library and 24 thread tests. It exercised a running turn that finishes, transcripts opened on demand, Unicode progress text, final-answer copying, a missing root on a long page, interrupted turns, interleaved messages, tools before the first external update and explicit ChatGPT commentary without tools. New native turns record the length and digest of text before each tool. If that prefix was edited or the original boundary is missing, Fiote keeps the unverified text visible.
- All 53 Fiote interface library tests passed. These cover the draft meter, inspecting long Unicode text, paging the details panel, a 230-pixel-wide settings panel, cancelling edits and retaining changes typed while a save is pending.
