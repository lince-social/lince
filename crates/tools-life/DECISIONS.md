# Decisions taken while building `lince-tools-life`

The time and habit tools (the Time Castle with the work timer and time limits, the Karma Castle,
frequency, trust and instinct) on the content core. What each tool can do comes from today's
product (its parity list, `PARITY.md`); how it does it comes from the design
(`04-tuned-architecture.md`, `05ab`, `05ag`, `05k`, `05e`, `05f`, `05ah`, `05u`, and
`crates/components/PORTING.md`). Every place where the code departs from the design, fills a gap
the design leaves, or chooses between readings is listed here. **gap**: the design does not cover
it; **deviation**: done differently; **interim**: stands in until another workstream delivers;
**reading**: a choice between possible readings.

## Method

- **LF-1 — Parity first, from the product; behaviour from the design** (the owner's clean-room
  rule). Each tool's capabilities were collected from `crates/interface/src/native/<tool>*`, its
  tests, its Laboratory rules, its labels in `crates/i18n`, its view models in
  `crates/presentation-models` and the backend calls it makes, into `PARITY.md` as behaviour lines
  (`05ah` step 1). The old modules were read for *what* only; nothing of their structure, state
  handling or update loops is carried over. A line where the design has a better answer is marked
  "changed" with the design's default.
- **LF-2 — Line prefixes**: TC the Time Castle, WT the work timer, TL time limits, K the Karma
  Castle, F the Frequency Castle, TR the Trust Castle, I instinct. Tests name the lines they check.

## Shared parts

- **LF-3 — One shared second, armed only while read** (reading of `05ab` §3 and the owner's rule
  "a timer ticking on screen must cost only its own text, once a second"). `clock::Clock` holds the
  current second in one signal. A computation that shows time reads it through `Clock::second`,
  which arms a Content timer for the next whole second when none is armed; each tick advances the
  signal and arms the next one only while the signal still has readers. A countdown that is not
  built (its item released, hidden or too small) is not a reader, so a scene where no time is
  shown has no timer at all, and a shown countdown re-runs its own label and nothing else. The wall
  clock is a source the Program or a test replaces (`Clock::set_source`), so tests advance a fake
  clock and run Content's timers instead of waiting.
- **LF-4 — Shell, Program and other tools' parts are listed but not built here** (reading of `05ac`, `05x`;
  as tools-boards B-07). Store entries, restore messages, the component API, custom Castles, credits, the
  Laboratory and the tutorial's lesson engine appear in the lists for completeness; they belong to the shell
  and the Program (the saved scene). Parts another tool builds — the Protein Area that listens to "Record
  selected" (TC60–TC62), the Protein Castle that edits the castle's schedule source (TC88–TC90), the
  customisation panel (TC93), the Record card's "Work timer" field (WT3) — are reached through named events
  or a builder the Program installs with `World::set_ext`, never a dependency.
- **LF-5 — Time limits are the Stage's tooltip timer** (reading, from the inventory). The product's only time
  limit is a tooltip hiding 10 seconds after it appears (anchored tooltips never). On the new core the Stage
  holds that timer (`lince_wire::screen::TOOLTIP_NS`, stage `shell/screen.rs`, tools-workspace TT12–TT13), so
  TL1–TL6 hold without any code here and Content is not woken; TL7 (the Laboratory pausing deadlines) is the
  Laboratory's; nothing in the product sets another duration (TL8–TL9).
