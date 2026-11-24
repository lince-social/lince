# Decisions taken while building `lince-tools-boards`

The six boards (calendar, threads, communication, notifications, the assertion view and editor,
the ontology) on the content core. What each tool can do comes from today's product (its parity
list, `PARITY.md`); how it does it comes from the design (`04-tuned-architecture.md`, `05e`,
`05f`, `05k`, `05aa`, `05aj`, `05ac` §4, `05u`). Every place where the code departs from the
design, fills a gap the design leaves, or chooses between readings is listed here. **gap**: the
design does not cover it; **deviation**: done differently; **interim**: stands in until another
workstream delivers; **reading**: a choice between possible readings.

## Method

- **B-01 — Parity first, from the product; behaviour from the design** (the owner's rule for
  this round). Each tool's capabilities were collected from `crates/interface/src/native/<tool>*`,
  its tests, its Laboratory rules and its labels in `crates/i18n` into `PARITY.md`, as behaviour
  lines (`05ah` step 1). The old modules were read for *what* only; nothing of their structure,
  state handling or update loops is carried over. A line where the design has a better answer is
  marked "changed" with the design's default.
- **B-02 — Line prefixes**: N notifications, A the assertion view, E the assertion editor, C the
  calendar, T threads, M communication (media preview and calls), O the ontology. Tests name the
  lines they check.

## Shared parts

- **B-03 — Buttons take the keyboard** (reading of X3 and `02e` §10.2 "Focus"). Every button is
  focusable, so Tab reaches it and Enter or Space presses it through Content's defaults. The Todo
  in `lince-components` leaves its buttons pointer-only; the boards do not.
- **B-04 — Keyed children** (gap). Content offers virtual lists (rows by index) and effects that
  rebuild what they own. Toasts and open sections come and go one at a time and move without
  being rebuilt (`05ac` §4: "repeating a notice re-uses its toast; nothing is rebuilt but its
  count"), so `kit::keyed` keeps children in step with a list of keys: a new key builds its rows
  in a scope of its own, a removed key's scope is disposed, a moved key's rows are moved (owners
  move without being re-encoded).

## Scope of the parity lists

- **B-05 — Embedded parts are listed with the tool whose code builds them** (reading). The date picker of a
  Record's date field is listed with the calendar (C58–C69): the product builds it from the calendar's code. The
  Record card that hosts its "▦" button is Content's (`lince-components`), so the boards supply the picker and
  Content's card opens it. The Fiote session controls and conversation pane sit inside a thread and are listed
  with it (T76–T79); their details panels (instructions, usage, conversation choices) belong to the Fiote tool.
  Calls are their own section (M) though their bar sits on every thread page (T86).
- **B-06 — The assertion view is the product's "Assertion Castle"** (reading, from the product). It orders a
  Protein's Records by one assertion's quantity and renumbers them; listing, adding and removing one Record's
  assertions is the assertion editor. `05k`'s "Assertion list: a list; rows can be dragged" is the former.
- **B-07 — Shell and Program parts are listed but not built here** (reading of `05ac`, `05x`). Store entries,
  the deletion question of an item's close button, recovery messages, custom Castles, component pushes and the
  tutorial's steps appear in the lists for completeness. They belong to the shell and the Program (the saved
  scene); a board exposes its definition, its saved settings and named events for them.
- **B-08 — The product's "Local media test" panel is not carried over** (gap). No item kind or menu reaches
  it; only `crates/sandbox/examples/media_probe.rs` shows it. It is a developer probe of the media crate, not a
  product capability, so it has no parity lines (M section preamble).

## Needs sent to `main` (with the local stand-in used meanwhile)

Recorded as they are sent; each names the capability, its owner and the stand-in.
