# Parity: Information, Inspection, the influence report, the Source view

What the old modules (`crates/interface/src/native/{information,inspection,influence_report,source_view}`)
give the user, against this crate. The full behaviour lists are in `crates/tools-records/PARITY.md`
(IF1–IF54, IN1–IN46, IR1–IR36, SV1–SV86); the numbers below are those lines. **built**: in the
code, wired into lince-next, compiled, never run (the owner's order of 28 November). **changed**:
built another way, with why. **dropped** and **waits**: not built, with why.

## Information (`information.rs`)

1. IF1, IF3 — the edit panel's Information page, built each time the tab is chosen: **built** (hosted through `lince_tool_hosts::InformationPage`).
2. IF2 — "Open Information" on an update notice: **built before** (Boards' event, `crates/next/src/boards.rs`).
3. IF4 — "Laboratory": **built** as the event `open-laboratory`; nothing hears it until the test driver is ported (chunk 8).
4. IF5–IF7 — the build's lines, and the notice without the information service: **built**.
5. IF8–IF11 — update status, what was found, the note, the last error: **built**; the status is a polite live line (**changed**, X3).
6. IF12–IF16 — "Check for updates", the automatic toggle, "Download and restart", the Park line, checks disabled: **built**. The toggle shows its new value at once and goes back with the reason (**changed**, `05f` §8).
7. IF17 — a missing update service or a full queue: **changed**: the reason shows on the page, not as a notice.
8. IF18–IF21 — "Save and restart" and the restart once work is saved: **waits on the Program**: the button emits `restart-for-update`; lince-next has no exit path that checks saved text and starts the new file (the old one is `crates/lince/src/main.rs`).
9. IF22 — every state change rebuilt the part and lost focus: **changed**: only lines that changed change.
10. IF23–IF25 — the service's own checks, automatic installing, the "update available" notice: the backend's; the notice is Boards'.
11. IF26–IF34 — "Sync activity": summary, limits, the history toggle, its error, queues, pending items, "Only the first pending items are shown.": **built**.
12. IF35, IF36 — history in pages with "Latest activity" and "Older activity": **changed**: one list that grows with "Show older activity" (`05u` #31); an entry shows when it happened (UTC) instead of minutes ago, which went stale while shown.
13. IF37–IF39 — "Keep 1/7/30 days", the history toggle, "Clear recent history", the backend's refusals: **built**; presses show at once and are never ignored (**changed**).
14. IF40, IF41 — asked every 3 seconds while shown: **changed**: subscribed while a copy shows, computed again at each sync event, nothing while hidden or idle.
15. IF42–IF44 — nothing saved, no store entry: **built** (nothing to do).
16. IF45 — translations of seven labels: **dropped** for now: the new interface has no translation layer yet.
17. IF46 — Inspection's name of the tab's connection: **dropped** with IN29–IN32's product names (see Inspection 5).
18. IF47, IF54 — the tutorial's `InspectInformation`: **waits** on the tutorial (instinct, chunk 5).
19. IF48–IF53 — Laboratory cases: not ported (rule 5); unit tests beside the code cover IF6, IF12–IF18, IF28, IF29.
20. The same section at the end of the Sync Castle (IF26): **built** as `Insight::sync_activity`; hosting it needs a key in `crates/tool-hosts` when the Sync Castle is ported.

## Inspection (`inspection.rs`)

1. IN1–IN3 — five toggles per canvas, off at start, never saved, kept across edit mode: **built** (hosted through `InspectionToggles`).
2. IN4–IN10, IN35 — choosing the element: **changed**: the Stage's selection is the choice (pointer or keyboard, X3); with "Click: on" the selected element is inspected; turning Click off or leaving edit mode lets it go. "Hover" is a toggle with nothing behind it: Content is not told what the pointer is over on the canvas.
3. IN18–IN21, IN29–IN32 — the inspected element's wiring: **changed**: listed as text under the toggles ("{control} Clicked", "Slider changed number", "{field} Text Changed", "Tooltip: {text}"), read from the element's rows when it or a toggle changes; at most 24 lines.
4. IN11–IN17, IN22–IN28 — outlines, connection lines, labels and hidden previews drawn over the canvas: **waits on the Stage**: Content knows no positions and has no overlay to draw in; a new overlay is GPU-path work (rule 16). With "Groups", "Events" or "Hidden" on the panel says so.
5. IN29, IN30 — the product's declared connection names ("Edit Panel Clicked Open", …): **dropped**: controls are named by their accessible name; tools talk through named events (`05e` §10), which the overlay would draw.
6. IN33, IN34 — Lince's own interface left out: **changed**: there is no separate class of interface elements (`05u` #38); whatever the Stage lets the user select can be inspected.
7. IN36, IN37, IN46 — the tutorial's `InspectControl`: **waits** on the tutorial.
8. IN38 — nothing saved: **built**. The Program's saved `inspect.*` settings are no longer written once the toggles are hosted.
9. IN39–IN45 — Laboratory cases: not ported (rule 5).

## The influence report (`influence.rs`)

1. IR1 — the section on General: **built** (hosted through `InfluenceReport`).
2. IR2 — the report narrowed to one Area on the Areas page: **waits** on the Areas page and its key.
3. IR3–IR5 — the subject: **built**: the element selected last, kept while it exists; chosen only while a report shows (**changed**). Content cannot tell an Area from another element, so a selected Area can be the subject.
4. IR6 — "Select a Sand to inspect its evaluated rules." and "Waiting for rule evaluation.": **built**.
5. IR7–IR17 — the evaluation's text: **built as rows over plain data** (`influence::Evaluation`), one row per line and per Area (**changed**, `05f` §3); **waits on Content and the Program** for the data: Content sends no `DynCmd::Explain` and drops `DynContentEvent::Influence`, so nothing can ask Dynamics yet. Until `Insight::set_rules` is called the section names the subject and says "Rule evaluation is not available yet.".
6. IR18–IR22 — "Pause workspace rules", the two limits, "Pause {Area}": **built** over `influence::Rules`; shown once the Program gives the rules. The Program has no rule settings yet (`WorldSettings::rules_paused` exists in Dynamics; no `Setting` reaches it).
7. IR23–IR30 — what the pauses and limits do, and where they are saved: Dynamics' and the Program's.
8. IR31 — nothing of the section saved: **built**.
9. IR32–IR36 — Laboratory cases: not ported (rule 5).

## The Source view (`source.rs`, `outline.rs`, `outline/tree.rs`)

1. SV1 — a canvas item "Source", 680 × 720, no store entry: **built** (`insight.source`).
2. SV2–SV4 — the address field, "Open source", the status, the content: **built**; Enter in the field opens too and the status is announced (**changed**, X3); the content fills the item instead of 340 px.
3. SV5, SV6, SV37–SV55 — the Sync Castle's "Sources" section (previews with inputs and options, adding to the Cell, updates, Karma, audit, extract, export): **not this module's port**: it belongs with the Sync Castle (chunk "sync"); the canvas item only reads.
4. SV7, SV8, SV11, SV13–SV19 — opening a source, a folder or a text file through the local Cell, the address the backend resolved put in the field, a new request replacing an old one, the backend's reasons: **built**. A reference from a remote Organ's Record (SV8) still asks the local Cell: **waits on the backend** boundary for Organ sessions.
5. SV9 — no connection: **changed**: the run's refusal shows; the view never stays at "Working…".
6. SV10, SV34 — a Record of this Cell: **built** as the event `open-record-uid`, which the Program turns into the Record tools' "open-record". "Select Record" (SV34, SV45) is the Sources section's.
7. SV12 — a web page: **built** as the event `open-link`; **nothing hears it yet** (the Link item is not ported).
8. SV12, SV56–SV64 — media files and the media block: **waits** on the media tools (chunks 7 and 8): the view emits `open-resource` and says so.
9. SV20–SV27 — the outline: count line, "Expand all" / "Collapse all", rows per document with "▸"/"▾" and "👁", collapsed at first: **built** as one virtual list (**changed**: only rows in view exist; a toggle changes its own rows). "Rules and vocabulary" (SV20, SV43, SV44) is the Sources section's.
10. SV28, SV29 — a folder's tree; "👁" on a file opens it in a new Source view: **built** (`open-source`).
11. SV30–SV33, SV36 — a previewed document's Records: title and state, the review notice, the body, assertions, links that open in this view, "Open file": **built**. The body is plain text (**changed**: the description's rich text and its links are another module, chunk 2); "Select file" is the Sources section's.
12. SV35 — a Record's resource as a media block: **waits** on the media tools.
13. SV65–SV74 — the Record source card: **not this module's port**: it lives in the Record cards (`record_extensions`, `full_record`).
14. SV75–SV78 — following a reference from rich text: **built on this side**: anything that emits `open-source` gets a Source view that opens it; the routing of links is the description's.
15. SV79, SV80 — names, tooltips, expanded states: **built** (**changed** as the list says).
16. SV81–SV83 — saved: the address; restored without opening: **built**. The selected parts, inputs and chosen Record are the Sources section's.
17. SV84 — the recovery report for invalid saved views: **dropped**: an address that does not read comes back empty.
18. SV85, SV86 — closing forgets its request; English only: **built**.
19. `outline/tree.rs` — the product's engine-free tree: **reused as it is** (its profiling span, a backend type, taken out); `bare` and `link_label` are rewritten on plain text, without the address parser of `lince-resources`.
