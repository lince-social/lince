# Decisions taken while building `lince-tools-records`

The Record tools on the content core: the full Record view with its extensions, Record creation,
the relation and Protein castles, the description editor, the source view, information,
inspection and the influence report. What each tool can do comes from today's product (its parity
list, `PARITY.md`); how it does it comes from the design (`04-tuned-architecture.md`, `05ai`,
`05ah`, `05r`, `05k`, `05e`, `05f`, `05y`, `05z`, `05u`) and the guide `crates/components/PORTING.md`.
Every place where the code departs from the design, fills a gap the design leaves, or chooses
between readings is listed here. **gap**: the design does not cover it; **deviation**: done
differently; **interim**: stands in until another workstream delivers; **reading**: a choice
between possible readings.

## Method

- **RE-1 — Parity first, from the product; behaviour from the design** (the owner's clean-room
  rule, `07-workstreams.md` §1). Each tool's capabilities were collected from
  `crates/interface/src/native/<tool>*`, its tests, its Laboratory rules, its labels in
  `crates/i18n` and the places that register, save or open it, into `PARITY.md`, as behaviour
  lines (`05ah` step 1). The old modules were read for *what* only; nothing of their structure,
  state handling or update loops is carried over. A line where the design has a better answer is
  marked "changed" with the design's default.
- **RE-2 — Line prefixes**: RV the full Record view, RX Record extensions, RC Record creation and
  search, RL the relation Castle, PC the Protein Castle, DE the description, SV the source view,
  IF information, IN inspection, IR the influence report. Tests name the lines they check.

## Scope

- **RE-3 — Message content is Boards'** (`main`, 27 November; `07-workstreams.md` §2 updated):
  the composer, the display of a message's parts and attachments live in threads, so
  `native/message_content*` has no parity list here.
- **RE-4 — Parts built by another crate are hosted through an extension the Program installs**
  (`main`, 27 November). The assertion editor is Boards' (`assertions::editor`, with a draft mode
  whose handle the host reads). The full Record view and the creation form host it through a
  builder the Program installs with `World::set_ext`, so this crate never depends on
  `lince-tools-boards` (`05x`: a tool depends on `lince-content`, and on `lince-components` only
  for the card bodies it reuses). The same pattern holds for any part of another crate.
- **RE-5 — The canvas title cards of `native/record_view.rs` are not carried over** (reading, as
  Boards' B-08). They would give every local Record a 232 × 176 card in the first workspace, but
  their plugin has not been registered since commit 66cf3507 (17 September 2026): no product path
  shows them, only their six Laboratory cases run them. `PARITY.md` describes them in a paragraph
  without numbered lines. Saved "Record placements" of older workspaces are the Program's to read
  and drop.
