# Why Fiote took eight minutes to finish a short reply

TAK identified a duplicated prompt and a save on every streamed fragment before its own report stopped. This is the follow-up investigation. The [implementation checklist](fiote-development.md) tracks the changes and tests.

## Does a local Codex installation slow down ChatGPT?

The native ChatGPT connection signs in through a browser. [The adapter](crates/fiote/src/communication/chatgpt.rs) sends a streaming HTTP request to the Responses API using that session. The login token authenticates the request. The model's output tokens arrive in the response. There is no local Codex process in this path and no per-token speed limit in the adapter. See [OpenAI's direct inference guide](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference).

An external agent configured through the Agent Client Protocol (ACP) can run its own program, model, tools and session. Its startup and context costs are separate. Keeping compatible sessions alive saves startup work. Changing the supplied instructions or tool access requires refreshing that session.

## Where the time went

| Observation from the original thread | What it tells us |
| --- | --- |
| A greeting used 5,399 input tokens. The next request used 5,453. | Even trivial conversation carried a large fixed cost. |
| The next reply produced 1,093 output tokens in 523 seconds. The first saved text appeared about 2.2 seconds in. | The long delay was mostly **after writing began**. The observed rate was about 2.1 output tokens per second across the whole turn. |
| The reply generated 1,089 collaborative text edits before completion. | Almost every output token corresponded to a persistent edit. The adapter awaited each update before consuming more text. |
| A later tools-only request returned 434 output tokens in about 11 seconds. A short paragraph with a command took about 96 seconds for 151 tokens. | The difference warrants measuring visible text and tools separately. The requests differed in other ways too. |
| The first report attempt hit a database lock. The retry reached 79,046 input tokens on one call and stopped when a summary was too long. | The active context, cumulative usage over many calls and a failed compaction are three separate issues. |

Each collaborative edit can involve a permission check, a merge with human edits, storage and notifications. During a separate 62-second observation, seven new schedule forecast snapshots each reached about 859 MB. Repeated copies could compete with message writes. The old measurements cannot assign a share of the delay to storage, rendering, the network or model generation.

## Changes to delivery

1. [The stream reader](crates/fiote/src/runtime/stream.rs) accepts new text while one writer saves a revision. The first update is eligible immediately. While work continues, saves start at most about once every 160 ms and combine changes accumulated since the preceding save. Completion and interruption drain pending text without waiting for the next interval.
2. The writer still uses collaborative editing. It keeps the latest pending text instead of queuing a full copy per fragment. Retrying a transient database lock uses the same operation ID.
3. [The projection scheduler](crates/engine/src/projection.rs) groups invalidations while replies run, limits the postponement to 30 seconds and drops superseded calculations. A change that matters to a forecast can still trigger an update.
4. Provider connections can reuse HTTP clients. Request timings distinguish preparation, first and last provider text, provider completion, first saved text, time spent saving and preceding tool activity. Overlapping durations must not be added together. A completed save can still precede a visible frame.
5. The external agent reader can accept more text while a periodic save is outstanding. It completes pending saves before activity and permission boundaries so the conversation stays in order. A short write failure on either path must leave the newest received text available for the interruption record.

## What belongs in context

The two original instruction bodies together contained 1,843 characters. The previous prompt grew to roughly 6,690 characters before project guidance. A tool description then repeated that prompt. The [instruction builder](crates/cell-services/src/fiote/behavior.rs) now joins the configured ancestor bodies from the root through the recipient. A tool can retrieve pinned instructions on demand. The descriptions of the tools themselves still count toward the input.

Keep a short stable prefix. Supply the selected skill bodies, project guidance and relevant task or delegation details separately. Leave Lince concepts, canvas recipes and delegation instructions in the local skill library until requested. User-edited skills stay in place when their startup selection changes. [Setup and file locations](fiote-development.md#choosing-what-a-fiote-receives) cover a project-only configuration and private skill management.

The context display estimates the last prepared request plus the draft. Closing a transcript changes what a person sees. Changing skill or tool selection, projecting long tool replies and compacting old history change what the model receives. Detailed command results can stay in receipts while the next request contains a smaller excerpt.

In the [verified example](fiote-development.md#integration-history), the startup skill accounted for 245 bytes and tool definitions took 14.5 KiB. For a coding Fiote that works only in one repository, I would keep skill discovery, turn off **Offer Lince tools, including through MCP**, and attach that repository with the minimum access the task needs. A Fiote that works with Lince Records or the canvas needs those tools available. Check the meter again after a request to see how much the change saved.

[Compaction](crates/fiote/src/conversation.rs) accounts for startup text and tool descriptions. A provider can supply native compaction. For a local summary that is still too long after retry, the harness bounds the summary on a valid text boundary, preserves the current request and retains the archive. If even the request and fixed inputs exceed the available space, the remedy is to shorten those inputs or increase the limit. Deleting old messages cannot make those inputs fit.

Lowering the budget can make a previous provider checkpoint too large. The native service can rebuild from the original messages and archived tool results. When an external program needs a fresh session, Fiote reserves room for the instructions, startup choices and current request. It then supplies the newest consecutive messages that fit. The inspector reports omitted history, which remains saved in the thread.

## What the checks establish

Two short signed-in ChatGPT requests each produced 63 output tokens and 59 visible updates. With a 250 ms artificial delay per save, each required five saves. The time from first to last text was 0.92 and 0.90 seconds. Both responses reported default service tier, zero cached tokens and zero reasoning tokens. A separate lookup exercised a tool round trip. The same test flow passed against local Ollama. These were debug checks with synthetic inputs on isolated data. They demonstrate that slow saves can be combined. They cannot establish a production speedup factor or an account-wide token rate.

For an optimized comparison, use the same machine, model, effort, tier, inputs and available tools. Compare a new and a warm session for plain text, a tool call, a mixed reply and a resumed external session. Record input, cached input, reasoning and output tokens, time to first provider text, first save and first painted frame, plus the full elapsed time. Repeat across fast and delayed storage and compare medians and slow runs. Keep the user's reasoning and service-tier selections fixed. The report retry used maximum reasoning effort, so comparing it directly with a cheap greeting would mislead. See [OpenAI's latency guidance](https://developers.openai.com/api/docs/guides/latency-optimization).
